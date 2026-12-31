local BD = require("ui/bidi")
local ButtonDialog = require("widgets/MangaMenu")
local InfoMessage = require("widgets/MangaNotice")
local InputDialog = require("ui/widget/inputdialog")
local UIManager = require("ui/uimanager")
local ConfirmBox = require("widgets/MangaConfirm")
local Trapper = require("ui/trapper")
local logger = require("logger")
local LoadingDialog = require("LoadingDialog")
local ffiutil = require("ffi/util")
local _ = require("gettext+")
local HorizontalGroup = require("ui/widget/horizontalgroup")
local HorizontalSpan = require("ui/widget/horizontalspan")
local VerticalGroup = require("ui/widget/verticalgroup")
local md5 = require("ffi/sha2").md5
local DataStorage = require("datastorage")
local LuaSettings = require("luasettings")
local NetworkMgr = require("ui/network/manager")

local Backend = require("Backend")
local DownloadChapter = require("jobs/DownloadChapter")
local DownloadUnreadChapters = require("jobs/DownloadUnreadChapters")
local DownloadSpecificChapters = require("jobs/DownloadSpecificChapters")
local DownloadUnreadChaptersJobDialog = require("DownloadUnreadChaptersJobDialog")
local Icons = require("Icons")
local MangaList = require("widgets/MangaList")
local Style = require("widgets/MangaStyle")
local addToPlaylist = require("handlers/addToPlaylist")
local setReadingStatus = require("handlers/setReadingStatus")
local ErrorDialog = require("ErrorDialog")
local MangaReader = require("MangaReader")
local MangaInfoWidget = require("MangaInfoWidget")
local CheckboxDialog = require("CheckboxDialog")
local Testing = require("testing")
local calcLastReadText = require("utils/calcLastReadText")
local timeAgo = require("utils/timeAgo")
local isBeforeChapter = require("utils/isBeforeChapter")
local filterChaptersByLang = require("utils/filterChaptersByLang")
local findLastRead = require("utils/findLastRead")
local getChapterDisplayName = require("utils/getChapterDisplayName")

local TrackingMenu = require("TrackingMenu")
local findNextChapter = require("chapters/findNextChapter")
local findPreviousChapter = require("chapters/findPreviousChapter")


--- @class ChapterListing : { [any]: any }
--- @field manga Manga
--- @field raw_chapters Chapter[]
--- @field chapters Chapter[]
--- @field langs BaseOption[]
--- @field chapter_sorting_mode ChapterSortingMode
--- @field preload_jobs {[string]: DownloadChapter}
local ChapterListing = MangaList:extend {
  name = "chapter_listing",
  is_enable_shortcut = false,
  is_popout = false,
  title = _("Chapter listing"),
  -- Chapter rows have no cover, so they are shorter than manga rows.
  row_height = Style.px(100),

  -- the manga we're listing
  manga = nil,
  -- list of chapters
  raw_chapters = {},
  chapters = {},
  langs = {},
  langs_selected = {},
  chapter_sorting_mode = nil,
  -- callback to be called when pressing the back button
  on_return_callback = nil,
  -- scanlator filtering
  selected_scanlator = nil,
  available_scanlators = {},
  -- keep track of preloads
  preload_count = 0,
  preload_jobs = nil,
}

function ChapterListing:init()
  local page = self.page
  MangaList.init(self)
  self.page = page

  self.paths = { 0 }
  -- idk might make some gc shenanigans actually work
  self.on_return_callback = nil

  -- we need to do this after updating
  self:updateChapterList()

  self.preload_jobs = {}
end

function ChapterListing:onClose(call_return)
  UIManager:close(self)
  if self.on_return_callback and call_return ~= false then
    self.on_return_callback()
  end
end

function ChapterListing:readSettings()
  if self.r_settings == nil then
    self.r_settings = LuaSettings:open(DataStorage:getSettingsDir() .. "/rakuyomi_lang.lua")
  end

  return self.r_settings
end

--- Fetches the cached chapter list from the backend and updates the menu items.
--- @param force boolean|nil fetch the list again even when one is loaded:
--- after a refresh, a bulk mark or a download, the chapters changed on the
--- backend. When that fetch fails, the list already shown stays.
function ChapterListing:updateChapterList(force)
  if force or #self.raw_chapters < 1 then
    local response = Backend.listCachedChapters(self.manga.source.id, self.manga.id)

    if response.type == 'ERROR' then
      ErrorDialog:show(response.message)

      if #self.raw_chapters < 1 then
        return
      end
    else
      self.raw_chapters = response.body
      self._refresh_langs_selected = true
    end
  end

  if self._refresh_langs_selected == true then
    local langs_set = {}
    local langs_list = {}
    for __, chapter in ipairs(self.raw_chapters) do
      local lang = chapter.lang or "unknown"
      if not langs_set[lang] then
        langs_set[lang] = true
        table.insert(langs_list, lang)
      end
    end

    -- Load / initialize language preferences only when it matters (2+ langs)
    if #langs_list >= 2 then
      table.sort(langs_list)
      self.langs = {}
      for __, lang in ipairs(langs_list) do
        table.insert(self.langs, { id = lang, name = lang })
      end
      local key = self:hashMangaId() .. "_lang"
      self.langs_selected = self:readSettings():readSetting(key, {})
      -- If no preferences are set, default to selecting all available languages
      if not self.langs_selected or #self.langs_selected == 0 then
        self.langs_selected = langs_list
      end
      self:patchTitleBar(#self.langs_selected)
      UIManager:setDirty(self.show_parent, "ui", self.dimen)
      self.chapters = filterChaptersByLang(self.raw_chapters, self.langs_selected)
    else
      -- Single-language manga: no language UI/filtering needed
      self.langs = {}
      self.langs_selected = {}
      self.chapters = self.raw_chapters
      self:patchTitleBar(0)
    end

    self:extractAvailableScanlators()
    self:loadSavedScanlatorPreference()
    self._refresh_langs_selected = false
  end

  self:updateItems()
end

--- The filter button shows how many languages are chosen; drawn with the
--- rows, so this only remembers the number.
--- @private
--- @param count_lang number
function ChapterListing:patchTitleBar(count_lang)
  self.count_lang = count_lang
end

-- ---------------------------------------------------------------------------
-- The redesigned screen
-- ---------------------------------------------------------------------------

--- The manga's title is right below, in the header: the bar names the
--- screen instead of repeating it.
function ChapterListing:barLabel()
  return _("Chapters")
end

--- Languages and scanlator, when the manga has a choice of either.
function ChapterListing:hasFilters()
  return #self.langs >= 2 or #(self.available_scanlators or {}) > 1
end

function ChapterListing:openFilterDialog()
  local dialog
  local buttons = {}
  if #self.langs >= 2 then
    table.insert(buttons, { {
      text = _("Languages") .. " (" .. #self.langs_selected .. ")",
      callback = function()
        UIManager:close(dialog)
        self:showSelectLanguage()
      end,
    } })
  end
  if #(self.available_scanlators or {}) > 1 then
    table.insert(buttons, { {
      text = _("Scanlator") .. ": " .. (self.selected_scanlator or _("All")),
      callback = function()
        UIManager:close(dialog)
        self:showScanlatorDialog()
      end,
    } })
  end
  dialog = ButtonDialog:new { title = _("Filter chapters"), buttons = buttons }
  UIManager:show(dialog)
end

function ChapterListing:barButtons()
  local buttons = {}
  if self:hasFilters() then
    local filtered = self.selected_scanlator ~= nil or (#self.langs >= 2 and #self.langs_selected < #self.langs)
    table.insert(buttons, Style.textButton {
      text = _("FILTER"),
      width = Style.px(150),
      height = Style.BUTTON,
      size = 22,
      dark = filtered,
      on_tap = function() self:openFilterDialog() end,
    })
  end
  table.insert(buttons, Style.iconButton { icon = "appbar.menu", on_tap = function() self:openMenu() end })
  return buttons
end

--- The chapters the list shows: the scanlator filter applied.
function ChapterListing:shownChapters()
  if not self.selected_scanlator then
    return self.chapters
  end
  local shown = {}
  for __, chapter in ipairs(self.chapters) do
    if (chapter.scanlator or _("Unknown")) == self.selected_scanlator then
      table.insert(shown, chapter)
    end
  end
  return shown
end

--- "Ch. 12", "Vol. 3 Ch. 12", or the title when there is no number.
--- @param chapter Chapter
local function shortName(chapter)
  local parts = {}
  if chapter.volume_num ~= nil then
    table.insert(parts, _("Vol.") .. " " .. chapter.volume_num)
  end
  if chapter.chapter_num ~= nil then
    table.insert(parts, _("Ch.") .. " " .. chapter.chapter_num)
  end
  if #parts == 0 then
    return chapter.title or "?"
  end
  return table.concat(parts, " ")
end

--- Cover, title, counts and the main actions for this manga.
function ChapterListing:buildHeader(width)
  local manga = self.manga
  local cover_w, cover_h = Style.px(132), Style.px(190)
  local text_w = width - 2 * Style.MARGIN - cover_w - Style.px(26)

  -- Counted over the rows shown, so the numbers match the list below
  -- when a scanlator filter is on.
  local shown = self:shownChapters()
  local total, read, downloaded = #shown, 0, 0
  for __, chapter in ipairs(shown) do
    if chapter.read then read = read + 1 end
    if chapter.downloaded then downloaded = downloaded + 1 end
  end

  local chips = {}
  -- The chapter readContinue would open; not offered when it is locked.
  local next_chapter = findLastRead(self.chapters)
  if next_chapter and not next_chapter.locked then
    table.insert(chips, {
      text = (read > 0 and _("RESUME") or _("START")) .. " " .. Style.upper(shortName(next_chapter)),
      dark = true,
      on_tap = function() self:readContinue(false) end,
    })
  end
  if read < total then
    table.insert(chips, { text = _("DOWNLOAD UNREAD"), on_tap = function() self:onDownloadUnreadChapters() end })
  end
  table.insert(chips, { text = _("STATUS"), on_tap = function() setReadingStatus(manga) end })
  table.insert(chips, { text = _("CATEGORY"), on_tap = function() addToPlaylist(manga) end })
  -- Last, so it gets the full-width row when the grid is odd.
  -- Not for the stand-in manga made when opening a downloaded chapter
  -- file, which says "not in library" without knowing (it has no title).
  if manga.in_library == false and manga.title and manga.title ~= "" then
    table.insert(chips, { text = _("ADD TO LIBRARY"), on_tap = function() self:addToLibrary() end })
  end

  local info = VerticalGroup:new {
    align = "left",
    Style.text { text = manga.title or "", size = 34, bold = true, max_width = text_w },
    Style.vspace(Style.px(8)),
  }
  if manga.source and manga.source.name then
    table.insert(info, Style.text { text = manga.source.name, size = 22, color = Style.SUBTLE, max_width = text_w })
    table.insert(info, Style.vspace(Style.px(6)))
  end
  table.insert(info, Style.text {
    text = string.format(_("%d chapters · %d read · %d downloaded"), total, read, downloaded),
    size = 22,
    color = Style.SUBTLE,
    max_width = text_w,
  })
  table.insert(info, Style.vspace(Style.px(16)))
  table.insert(info, Style.chips(chips, text_w))

  return VerticalGroup:new {
    align = "left",
    Style.vspace(Style.px(26)),
    HorizontalGroup:new {
      align = "top",
      HorizontalSpan:new { width = Style.MARGIN },
      Style.cover(manga.manga_cover, manga.title, cover_w, cover_h),
      HorizontalSpan:new { width = Style.px(26) },
      info,
    },
    Style.vspace(Style.px(22)),
    Style.rule(width, Style.RULE),
  }
end

--- @private
function ChapterListing:hashMangaId()
  ---@type Manga
  local manga = self.manga
  local key = md5(manga.source.id .. "/" .. manga.id)

  return key
end

--- @private
function ChapterListing:showSelectLanguage()
  local key = self:hashMangaId() .. "_lang"
  ---@diagnostic disable-next-line: redundant-parameter
  local dialog = CheckboxDialog:new {
    title = _("Languages"),
    current = self.langs_selected,
    options = self.langs,
    update_callback = function(value)
      self.langs_selected = value
      self._refresh_langs_selected = true
      self:readSettings():saveSetting(key, value)
      self:readSettings():flush()

      self.chapters = filterChaptersByLang(self.raw_chapters, self.langs_selected)
      self:extractAvailableScanlators()
      self:loadSavedScanlatorPreference()
      self:updateItems()

      self:patchTitleBar(#self.langs_selected)
      UIManager:setDirty(self.show_parent, "ui", self.dimen)
    end
  }

  UIManager:show(dialog)
end

-- Load saved scanlator preference from backend
function ChapterListing:loadSavedScanlatorPreference()
  if self._scanlator_loaded then return end
  local response = Backend.getPreferredScanlator(self.manga.source.id, self.manga.id)

  self.selected_scanlator = nil
  self._scanlator_loaded = true

  if response.type == 'SUCCESS' and response.body then
    for __, available_scanlator in ipairs(self.available_scanlators) do
      if available_scanlator == response.body then
        self.selected_scanlator = response.body
        break
      end
    end
  end
end

-- Extract unique scanlators
function ChapterListing:extractAvailableScanlators()
  local scanlators = {}
  local scanlator_set = {}

  for __, chapter in ipairs(self.chapters) do
    local scanlator = chapter.scanlator or _("Unknown")
    if not scanlator_set[scanlator] then
      scanlator_set[scanlator] = true
      table.insert(scanlators, scanlator)
    end
  end

  table.sort(scanlators)

  self.available_scanlators = scanlators
  self._scanlator_loaded = false
end

--- Updates the menu item contents with the chapter information
--- @private
function ChapterListing:updateItems()
  if #self.chapters > 0 then
    self.item_table = self:generateItemTableFromChapters(self.chapters)
    self.multilines_show_more_text = false
    self.items_per_page = nil
  else
    self.item_table = self:generateEmptyViewItemTable()
    self.multilines_show_more_text = true
    self.items_per_page = 1
  end

  MangaList.updateItems(self)
end

-- ---@private
-- ---@param chapter Chapter
-- ---@return Chapter
-- function ChapterListing:findRootChapter(chapter)
--   for __, root in ipairs(self.chapters) do
--     if root.id == chapter.id then
--       return root
--     end
--   end

--   ---@diagnostic disable-next-line: missing-return
--   assert(false, "not found chapter reference")
-- end

--- @private
function ChapterListing:generateEmptyViewItemTable()
  return {
    {
      text = _("No chapters found.") .. "\n" .. _("Swipe down on the list to refresh it."),
      dim = true,
      select_enabled = false,
    }
  }
end

--- @private
function ChapterListing:generateItemTableFromChapters(chapters)
  -- Filter chapters by selected scanlator
  local filtered_chapters = chapters
  if self.selected_scanlator then
    filtered_chapters = {}
    for __, chapter in ipairs(chapters) do
      local chapter_scanlator = chapter.scanlator or _("Unknown")
      if chapter_scanlator == self.selected_scanlator then
        table.insert(filtered_chapters, chapter)
      end
    end
  end

  local indexed = {}
  for i, ch in ipairs(filtered_chapters) do
    indexed[i] = {
      index = i,
      volume_num = ch.volume_num,
      chapter_num = ch.chapter_num,
      last_updated = ch.last_updated,
      ch = ch,
    }
  end

  if self.chapter_sorting_mode == 'chapter_ascending' then
    table.sort(indexed, isBeforeChapter)
  else
    table.sort(indexed, function(a, b) return not isBeforeChapter(a, b) end)
  end

  local item_table = {}
  local next_chapter = findLastRead(chapters)

  for __, entry in ipairs(indexed) do
    local chapter = entry.ch
    local item = self.renderChapterItem(chapter, #self.langs >= 2, not self.selected_scanlator)
    item.chapter = chapter
    if next_chapter and chapter.id == next_chapter.id and not chapter.locked then
      item.tag = _("RESUME")
      item.tag_dark = true
      item.tag_soft = false
    end
    table.insert(item_table, item)
  end

  return item_table
end

---@param chapter Chapter
---@param show_langs boolean
---@param show_scanlator boolean
function ChapterListing.renderChapterItem(chapter, show_langs, show_scanlator)
  local text_parts = {}
  if chapter.volume_num ~= nil then
    -- FIXME we assume there's a chapter number if there's a volume number
    -- might not be true but who knows
    table.insert(text_parts, _("Volume") .. " " .. chapter.volume_num .. ", ")
  end

  if chapter.chapter_num ~= nil then
    table.insert(text_parts, _("Chapter") .. " " .. chapter.chapter_num .. " - ")
  end

  table.insert(text_parts, chapter.title)

  -- Only show scanlator if not filtering by scanlator
  if chapter.scanlator ~= nil and show_scanlator then
    table.insert(text_parts, " (" .. chapter.scanlator .. ")")
  end

  -- The text that shows to the right of the menu item
  local mandatory_parts = {}
  if chapter.read then
    table.insert(mandatory_parts, Icons.FA_BOOK)
  end

  if chapter.last_read then
    table.insert(mandatory_parts, 1, " ")
    table.insert(mandatory_parts, 1, calcLastReadText(chapter.last_read))
  end

  if chapter.downloaded then
    table.insert(mandatory_parts, Icons.FA_DOWNLOAD)
  end

  local post_text = nil
  if chapter.locked then
    post_text = _("Locked")
  end
  if show_langs and chapter.lang then
    post_text = (post_text and post_text .. " " or "") .. "(" .. chapter.lang .. ")"
  end

  -- For the redesigned list: a short title, one grey line, and a tag.
  -- The server fills a missing title with "Unknown title"; the row shows
  -- just the number instead.
  local title = shortName(chapter)
  if chapter.title and chapter.title ~= "" and chapter.title ~= title and chapter.title ~= "Unknown title" then
    title = title .. " \u{00B7} " .. chapter.title
  end
  local sub_parts = {}
  if chapter.last_read then
    table.insert(sub_parts, ffiutil.template(_("read %1"), timeAgo(chapter.last_read)))
  elseif chapter.last_updated then
    table.insert(sub_parts, ffiutil.template(_("released %1"), timeAgo(chapter.last_updated)))
  end
  table.insert(sub_parts, chapter.downloaded and _("downloaded") or _("not downloaded"))
  if chapter.scanlator ~= nil and show_scanlator then
    table.insert(sub_parts, chapter.scanlator)
  end
  if show_langs and chapter.lang then
    table.insert(sub_parts, chapter.lang)
  end
  local tag
  if chapter.locked then
    tag = _("LOCKED")
  elseif chapter.read then
    tag = _("READ")
  end
  -- READ is a grey stamp: the same shape as the black RESUME, but quieter.
  local tag_soft = tag ~= nil and chapter.read and not chapter.locked

  return {
    text = table.concat(text_parts),
    post_text = post_text,
    dim = chapter.locked,
    mandatory = chapter.locked and Icons.FA_LOCKED or table.concat(mandatory_parts),
    title = title,
    sub = table.concat(sub_parts, " \u{00B7} "),
    tag = tag,
    tag_soft = tag_soft,
  }
end

--- @private
function ChapterListing:onReturn()
  table.remove(self.paths, 1)
  self:onClose()
end

--- Shows the chapter list for a given manga. Must be called from a function wrapped with `Trapper:wrap()`.
---
--- @param manga Manga
--- @param onReturnCallback fun(): nil
--- @param accept_cached_results? boolean If set, failing to refresh the list of chapters from the source
--- will not show an error. Defaults to false.
--- @param focus_chapter_id? string If set, the chapter listing will scroll to and highlight the chapter with this ID.
--- @return boolean
function ChapterListing:fetchAndShow(manga, onReturnCallback, accept_cached_results, focus_chapter_id)
  accept_cached_results = accept_cached_results or false

  if NetworkMgr:isConnected() then
    local cancel_id = Backend.createCancelId()
    local refresh_chapters_response, cancelled = LoadingDialog:showAndRun(
      _("Refreshing chapters..."),
      function()
        return Backend.refreshChapters(cancel_id, manga.source.id, manga.id)
      end,
      function()
        Backend.cancel(cancel_id)

        local cancelledMessage = InfoMessage:new {
          text = _("Cancelled."),
        }
        UIManager:show(cancelledMessage)
      end,
      nil
    )

    if cancelled then
      return false
    end

    if refresh_chapters_response.type == 'ERROR' then
      ErrorDialog:show(_("Refresh chapter error") .. "\n\n" .. refresh_chapters_response.message)

      if not accept_cached_results then
        return false
      end
    end
  end

  local response = Backend.getSettings()

  if response.type == 'ERROR' then
    ErrorDialog:show(response.message)

    return false
  end

  local settings = response.body

  local ui = ChapterListing:new {
    manga = manga,
    chapter_sorting_mode = settings.chapter_sorting_mode,
    on_return_callback = onReturnCallback,
    covers_fullscreen = true, -- hint for UIManager:_repaint()
    page = self.page,
    preload_count = settings.preload_chapters,
  }
  ui.on_return_callback = onReturnCallback
  UIManager:show(ui)

  if focus_chapter_id and ui.item_table then
    for i, item in ipairs(ui.item_table) do
      if item.chapter and item.chapter.id == focus_chapter_id then
        ui.itemnumber = i
        ui:switchItemTable(nil, nil, i)
        break
      end
    end
  end

  Testing:emitEvent("chapter_listing_shown")

  return true
end

--- @private
function ChapterListing:onPrimaryMenuChoice(item)
  ---@type Chapter
  local chapter = item.chapter

  if chapter.locked then
    UIManager:show(InfoMessage:new { text = _("Chapter is locked") })
  else
    self:openChapterOnReader(chapter)
  end
end

--- @private
function ChapterListing:onContextMenuChoice(item)
  ---@type Chapter
  local chapter = item.chapter


  local dialog_context_menu

  local context_menu_buttons = {
    {
      {
        text = Icons.FA_OPEN .. " " .. _("Open"),
        callback = function()
          UIManager:close(dialog_context_menu)

          self:onPrimaryMenuChoice(item)
        end
      }
    },
    {
      {
        text = Icons.REFRESHING .. " " .. _("Refresh"),
        callback = function()
          UIManager:close(dialog_context_menu)

          self:revokeChapter(chapter, false)
          self:downloadChapter(chapter, nil, function(__)
            UIManager:show(InfoMessage:new { text = _("Chapter refreshed") })
          end)
        end
      },
      {
        text_func = function()
          return Icons.CHECK_ALL .. " " .. _(chapter.read and "Mark unread" or "Mark read")
        end,
        callback = function()
          UIManager:close(dialog_context_menu)
          self:markChapterAs(chapter, not chapter.read)
        end
      }
    },
    {
      {
        text_func = function()
          return Icons.FA_DOWNLOAD .. " " .. (chapter.downloaded and _("Remove") or _("Download"))
        end,
        callback = function()
          UIManager:close(dialog_context_menu)

          if chapter.downloaded then
            self:revokeChapter(chapter)
          else
            self:downloadChapter(chapter, nil, function(__)
              UIManager:show(InfoMessage:new { text = _("Chapter downloaded") })
            end)
          end
        end
      }
    }
  }
  dialog_context_menu = ButtonDialog:new {
    title = item.text,
    buttons = context_menu_buttons,
  }
  UIManager:show(dialog_context_menu)
end

--- @private
--- @param chapter Chapter
function ChapterListing:revokeChapter(chapter, hide_notify)
  Trapper:wrap(function()
    local revoke_chapter_response = LoadingDialog:showAndRun(
      _("Revoke chapter..."),
      function()
        return Backend.revokeChapter(self.manga.source.id, self.manga.id, chapter.id)
      end
    )

    if revoke_chapter_response.type == 'ERROR' then
      ErrorDialog:show(revoke_chapter_response.message)

      return
    end

    if revoke_chapter_response then
      chapter.downloaded = false
      chapter.file = nil
      self:updateItems()
    end

    if hide_notify ~= false then
      UIManager:show(InfoMessage:new { text = _("Removed chapter") })
    end
  end)
end

--- @private
--- @param chapter Chapter
--- @param value boolean
function ChapterListing:markChapterAs(chapter, value)
  Trapper:wrap(function()
    local toggle_mark_response = LoadingDialog:showAndRun(
      (value and _("Marking") or _("Un-marking")) .. " " .. _("chapter..."),
      function()
        return Backend.markChapterAsRead(self.manga.source.id, self.manga.id, chapter.id, value)
      end
    )

    if toggle_mark_response.type == 'ERROR' then
      ErrorDialog:show(toggle_mark_response.message)

      return
    end

    -- Mirror the backend state (Database::mark_chapter_as_read): marking read
    -- writes last_read = now, marking unread clears it. Keeping the in-memory
    -- copy in sync matters because findLastRead picks the resume chapter from
    -- `chapter.last_read or chapter.read` and the chapter info line also reads
    -- `chapter.last_read`; otherwise a chapter just marked unread still counts
    -- as read until the next full chapter refresh.
    if value then
      chapter.read = true
      chapter.last_read = os.time()
    else
      chapter.read = false
      chapter.last_read = nil
    end
    self:updateItems()
  end)
end

--- @private
function ChapterListing:onSwipe(arg, ges_ev)
  local direction = BD.flipDirectionIfMirroredUILayout(ges_ev.direction)
  if direction == "south" then
    self:refreshChapters()

    return
  end

  return MangaList.onSwipe(self, arg, ges_ev)
end

--- @private
function ChapterListing:refreshChapters()
  Trapper:wrap(function()
    if not NetworkMgr:isConnected() then
      UIManager:show(InfoMessage:new {
        text = _("Cannot refresh chapters while offline"),
      })

      return
    end

    local cancel_id = Backend.createCancelId()
    local refresh_chapters_response, cancelled = LoadingDialog:showAndRun(
      _("Refreshing chapters..."),
      function()
        return Backend.refreshChapters(cancel_id, self.manga.source.id, self.manga.id)
      end,
      function()
        Backend.cancel(cancel_id)
        local cancelledMessage = InfoMessage:new {
          text = _("Cancelled."),
        }
        UIManager:show(cancelledMessage)
      end
    )

    if cancelled then
      return
    end

    if refresh_chapters_response.type == 'ERROR' then
      ErrorDialog:show(refresh_chapters_response.message)

      return
    end

    self:updateChapterList(true)
  end)
end

--- @param manga Manga
--- @param read boolean mode mark read or unread
--- @param callback nil|function(number)
function ChapterListing:openMarkDialog(manga, read, callback)
  local dialog
  dialog = InputDialog:new {
    title = read and _("Mark read") or _("Mark unread"),
    input_hint = _("1 - 10.5, 20 - 100"),
    description = _("Mark chapters as read or unread") .. "\n\n" .. _("Leaving blank will select all"),
    buttons = {
      {
        {
          text = _("Cancel"),
          id = "close",
          callback = function()
            UIManager:close(dialog)
          end,
        },
        {
          text = _("Mark"),
          is_enter_default = true,
          callback = function()
            UIManager:close(dialog)

            local text = dialog:getInputText()


            Trapper:wrap(function()
              local response = LoadingDialog:showAndRun(
                _("Marking..."),
                function() return Backend.markChaptersAsRead(manga.source.id, manga.id, text, read) end
              )

              if response.type == 'ERROR' then
                ErrorDialog:show(response.message)

                return
              end

              UIManager:show(InfoMessage:new { text = _("Marked") })

              if callback ~= nil then
                callback(response.body)
              end
            end)
          end,
        },
      }
    }
  }

  UIManager:show(dialog)
  dialog:onShowKeyboard()
end

--- @param errors DownloadError[]
local function formatDownloadErrors(errors)
  if not errors or #errors == 0 then
    return _("No errors")
  end

  local max_items = 5
  local lines = {}

  for i = 1, math.min(#errors, max_items) do
    local err = errors[i]
    table.insert(lines, string.format(
      _("Page") .. " %d | %s (%d " .. _("attempts") .. ")",
      err.page_index,
      err.reason,
      err.attempts
    ))
  end

  if #errors > max_items then
    table.insert(lines, string.format(_("… and %d more errors"), #errors - max_items))
  end

  return table.concat(lines, "\n")
end

---@private
---@param chapter Chapter
---@param download_job DownloadChapter|nil
---@param callback fun(manga_path)
---@param retried boolean|nil Whether this call is the retry after a Wi-Fi reconnect.
function ChapterListing:downloadChapter(chapter, download_job, callback, retried)
  Trapper:wrap(function()
    -- A file found by an earlier preload, if it is still there: a chapter
    -- removed or revoked since then is downloaded again instead.
    if chapter.file ~= nil then
      local lfs = require("libs/libkoreader-lfs")
      if lfs.attributes(chapter.file, "mode") == "file" then
        return callback(chapter.file)
      end
      chapter.file = nil
    end
    -- If the download job we have is already invalid (internet problems, for example),
    -- spawn a new job before proceeding.
    if download_job == nil or (download_job.started and download_job:poll().type == 'ERROR') then
      download_job = DownloadChapter:new(chapter.source_id, chapter.manga_id, chapter.id, chapter.chapter_num)
    end

    if download_job == nil then
      ErrorDialog:show(_("Could not download chapter."))

      return
    end

    local time = require("ui/time")
    local start_time = time.now()

    local message = _(chapter.downloaded and "Loading chapter..." or "Downloading chapter...")
        .. '\nCh.' .. (chapter.chapter_num or _('unknown'))
        .. ' '
        .. (chapter.title or '')
    -- Start the job here, in the main process, not in the worker that
    -- waits for it: cancelling runs here, and needs the job id that start()
    -- records (issue #48). The worker only waits for the job to finish.
    local response_start = download_job:start()
    local runnable, onCancel, onConfirmCancel =
        function(onProgress)
          return download_job:runUntilCompletion(onProgress)
        end,
        function()
          download_job:requestCancellation()

          local cancelledMessage = InfoMessage:new {
            text = _("Download cancelled."),
          }
          UIManager:show(cancelledMessage)
        end,
        function(cancel)
          local confirm = ConfirmBox:new {
            text = _("Are you sure you want to cancel the download?"),
            ok_callback = cancel
          }
          UIManager:show(confirm)

          return confirm
        end

    local show_progress = G_reader_settings:isTrue("rakuyomi_show_download_progress", true)

    local response, cancelled
    if response_start.type == 'ERROR' then
      -- Could not start: handled below like a failed download, so the
      -- offline retry still applies, without opening the dialog.
      response = response_start
    elseif show_progress then
      response, cancelled = LoadingDialog:showAndRunWithProgress(
        message, runnable, onCancel, onConfirmCancel)
    else
      response, cancelled = LoadingDialog:showAndRun(
        message, runnable, onCancel, onConfirmCancel)
    end

    if cancelled then
      return
    end

    if response == nil then
      -- The worker waiting for the job died, so nothing waits for the
      -- download any more: do not leave it running unseen.
      download_job:requestCancellation()

      return
    end

    if response.type == 'ERROR' then
      if not NetworkMgr:isConnected() then
        if retried then
          -- The reconnect retry also failed while offline: stop here.
          ErrorDialog:show(response.message)

          return
        end

        -- The download failed because we're offline. Try to get back online
        -- (honoring the "action when Wi-Fi is off" setting), then retry once.
        local connection_pending = NetworkMgr.pending_connection
        local wifi_enable = NetworkMgr:beforeWifiAction(function()
          self:downloadChapter(chapter, nil, callback, true)
        end)

        if wifi_enable == false then
          ErrorDialog:show(response.message)
        elseif wifi_enable == nil and connection_pending then
          -- beforeWifiAction dropped our retry callback (EBUSY) because a
          -- previous connection attempt is still ongoing. Queue the retry for
          -- when it finishes instead of silently giving up.
          NetworkMgr:scheduleConnectivityCheck(function()
            self:downloadChapter(chapter, nil, callback, true)
          end)
        end

        return
      end

      ErrorDialog:show(response.message)

      return
    end

    chapter.downloaded = true
    chapter.on_tmpfs = response.body[3]

    if #response.body[2] > 0 then
      logger.err("Download job errors: ", response.body[1])

      UIManager:show(InfoMessage:new {
        text = formatDownloadErrors(response.body[2])
      })
    end

    local manga_path = ffiutil.realpath(response.body[1])

    logger.info("Waited ", time.to_ms(time.since(start_time)), "ms for download job to finish.")

    callback(manga_path)
  end)
end

--- @private
--- @param chapter Chapter
function ChapterListing:preloadChapters(chapter)
  local current_chapter_id = chapter.id
  for _ = 1, self.preload_count do
    -- The chapters the reader will open next, so they are ready.
    local preloadChapter = self:findNeighbour(findNextChapter, chapter)
    if preloadChapter == nil then
      logger.info("No more chapters to preload.")
      break
    end

    if preloadChapter.downloaded or preloadChapter.locked then
      logger.info("Chapter already downloaded or locked, skipping preload: ", preloadChapter.id)
      chapter = preloadChapter
      goto continue
    end

    if self.preload_jobs[preloadChapter.id] ~= nil then
      logger.info("Chapter already being preloaded: ", preloadChapter.id)
    else
      logger.info("Preloading chapter: ", preloadChapter.id)
      local preload_job = DownloadChapter:new(
        preloadChapter.source_id,
        preloadChapter.manga_id,
        preloadChapter.id,
        preloadChapter.chapter_num,
        current_chapter_id -- current_chapter_id: chapter user is reading
      )

      local job_status = preload_job:start()
      if job_status.type == 'ERROR' then
        logger.err("Could not start preload job for chapter ", preloadChapter.id, ": ", job_status.message)
      else
        self.preload_jobs[preloadChapter.id] = preload_job
      end
    end

    chapter = preloadChapter
    ::continue::
  end
end

function ChapterListing:prunePreloadJobs()
  for chapter_id, job in pairs(self.preload_jobs) do
    ---@type SuccessfulResponse<DownloadChapterJobCompleted>|PendingResponse<unknown>|ErrorResponse
    local status = job:poll()
    if status.type == 'SUCCESS' or status.type == 'ERROR' then
      logger.info("Pruning finished preload job for chapter: ", chapter_id)
      self.preload_jobs[chapter_id] = nil

      if status.type == 'SUCCESS' then
        local body = status.body
        for __, chapter in ipairs(self.chapters) do
          if chapter.id == chapter_id then
            chapter.downloaded = true
            chapter.file = body[1]
            chapter.on_tmpfs = body[3]
            break
          end
        end
      end
    end
  end
end

--- The chapter next to `chapter` (`find` is findNextChapter or
--- findPreviousChapter), keeping to the scanlation group the list is
--- filtered on, as the chapter picker does; all chapters when the filtered
--- ones have none.
--- @param find fun(chapters: Chapter[], chapter: Chapter): Chapter|nil
--- @param chapter Chapter
--- @return Chapter|nil
function ChapterListing:findNeighbour(find, chapter)
  if self.selected_scanlator then
    local found = find(self:shownChapters(), chapter)
    if found then
      return found
    end
  end
  return find(self.chapters, chapter)
end

--- The chapters in the order and with the filters this list shows them,
--- or every chapter when the list has not been drawn.
--- @return Chapter[]
function ChapterListing:displayedChapters()
  local shown = {}
  for __, item in ipairs(self.item_table or {}) do
    if item.chapter then
      table.insert(shown, item.chapter)
    end
  end
  if #shown == 0 then
    return self.chapters
  end
  return shown
end

--- @private
--- @param chapter Chapter
--- @param download_job DownloadChapter|nil
--- @param on_opened nil|fun(on_return_callback)
--- @param open_at_end boolean|nil open on the chapter's last page (going back from the next one)
function ChapterListing:openChapterOnReader(chapter, download_job, on_opened, open_at_end)
  self:downloadChapter(chapter, download_job, function(manga_path)
    -- "Manga I'm reading" on the sleep screen follows the manga you read.
    require("SleepScreen").apply(self.manga)
    local onReturnCallback = function()
      self:prunePreloadJobs()
      self:updateItems()
      -- Show the page holding the chapter last read. Each chapter opened
      -- gets its own callback, so `chapter` is the last one, not the first.
      for i, item in ipairs(self.item_table or {}) do
        if item.chapter and item.chapter.id == chapter.id then
          self:switchItemTable(nil, nil, i)
          break
        end
      end

      UIManager:show(self)
    end

    ---@param nextChapter Chapter
    local openChapter = function(nextChapter)
      if nextChapter and nextChapter.locked then
        UIManager:show(InfoMessage:new { text = _("Chapter is locked") })
        return
      end
      if chapter.on_tmpfs then
        Trapper:wrap(function()
          logger.info("revoking chapter", chapter.id)
          Backend.revokeChapter(chapter.source_id, chapter.manga_id, chapter.id, true)
        end)
      end

      local nextChapterDownloadJob = nextChapter and self.preload_jobs[nextChapter.id] or nil
      logger.info("opening next chapter", nextChapter)
      self:openChapterOnReader(nextChapter, nextChapterDownloadJob)
    end

    ---@param no_as_read boolean
    local onEndOfBookCallback = function(no_as_read)
      if not no_as_read then
        chapter.read = true -- good man
      end
      Trapper:wrap(function()
        if not no_as_read then
          Backend.markChapterAsRead(chapter.source_id, chapter.manga_id, chapter.id)
        end
        if chapter.on_tmpfs then
          logger.info("revoking chapter", chapter.id)
          Backend.revokeChapter(chapter.source_id, chapter.manga_id, chapter.id, true)
        end
      end)

      self:updateChapterList()
      self:prunePreloadJobs()

      local nextChapter = self:findNeighbour(findNextChapter, chapter)
      local nextChapterDownloadJob = nextChapter and self.preload_jobs[nextChapter.id] or nil

      if nextChapter ~= nil and nextChapter.locked then
        -- Stop here rather than try to download a locked chapter. Not
        -- skipped to a later unlocked one: that would jump over story.
        MangaReader:closeReaderUi(function()
          UIManager:show(self)
          UIManager:show(InfoMessage:new {
            text = _("Next chapter is locked") .. ":\n" .. getChapterDisplayName(nextChapter),
          })
        end)
      elseif nextChapter ~= nil then
        logger.info("opening next chapter", nextChapter)
        self:openChapterOnReader(nextChapter, nextChapterDownloadJob)
      else
        MangaReader:closeReaderUi(function()
          UIManager:show(self)
        end)
      end
    end

    ---@param at_end boolean|nil open the previous chapter on its last page
    local onBeginningOfBookCallback = function(at_end)
      local prevChapter = self:findNeighbour(findPreviousChapter, chapter)

      if prevChapter ~= nil and prevChapter.locked then
        UIManager:show(InfoMessage:new {
          text = _("Previous chapter is locked") .. ":\n" .. getChapterDisplayName(prevChapter),
        })
        return true
      end

      if prevChapter ~= nil then
        logger.info("opening previous chapter", prevChapter)
        local prevChapterDownloadJob = self.preload_jobs[prevChapter.id] or nil
        self:openChapterOnReader(prevChapter, prevChapterDownloadJob, nil, at_end)
        return true
      end

      return false
    end

    Trapper:wrap(function()
      Backend.updateLastReadChapter(
        chapter.source_id,
        chapter.manga_id,
        chapter.id
      )
    end)

    --- Manga is shown to user here.
    MangaReader:show({
      path = manga_path,
      on_end_of_book_callback = onEndOfBookCallback,
      on_beginning_of_book_callback = onBeginningOfBookCallback,
      chapter = chapter,
      -- The chapter picker lists them as this list does: sorted and filtered.
      chapters = self:displayedChapters(),
      viewer = self.manga.viewer,
      state_viewer = self.manga.state_viewer,
      on_rtl_changed = function(viewer)
        self.manga.viewer, self.manga.state_viewer = Backend.MangaViewerName[viewer],
            true
      end,
      on_open_chapter = openChapter,
      on_close_book_callback = function(chapter_self)
        Trapper:wrap(function()
          Backend.updateLastReadChapter(
            chapter_self.source_id,
            chapter_self.manga_id,
            chapter_self.id
          )
        end)
      end,
      on_return_callback = onReturnCallback,
      next_chapter = self:findNeighbour(findNextChapter, chapter),
      previous_chapter = self:findNeighbour(findPreviousChapter, chapter),
      open_at_end = open_at_end,
      -- HOME: tidy up as returning here would, then open rakuyomi's home on
      -- this manga rather than coming back to this list.
      on_home_callback = function()
        self:prunePreloadJobs()
        require("MangaHome").goHome({ id = self.manga.id, source_id = self.manga.source.id })
      end,
    })

    if self.preload_count > 0 then
      Trapper:wrap(function()
        self:preloadChapters(chapter)
      end)
    end

    self:onClose(false)

    if on_opened then
      on_opened(onReturnCallback)
    end
  end)
end

--- Asks how this manga's pages go and keeps the answer, as the reader's
--- own direction button does.
function ChapterListing:chooseReadingDirection()
  local current = MangaViewer[self.manga.viewer] or MangaViewer.DefaultViewer
  require("ReadingDirectionDialog").show(current, function(viewer)
    self.manga.viewer = Backend.MangaViewerName[viewer]
    self.manga.state_viewer = true
    Trapper:wrap(function()
      local response = Backend.setViewer(self.manga.source.id, self.manga.id, viewer)
      if response.type == 'ERROR' then
        ErrorDialog:show(response.message)
      end
    end)
  end)
end

--- @private
function ChapterListing:openMenu()
  local dialog

  local buttons = {
    {
      {
        text = Icons.FA_BELL .. " " .. _("Add to Library"),
        callback = function()
          UIManager:close(dialog)

          self:addToLibrary()
        end
      },
    },
    {
      {
        text = Icons.REFRESHING .. " " .. _("Refresh"),
        callback = function()
          UIManager:close(dialog)

          self:refreshChapters()
        end
      },
      {
        text = Icons.INFO .. " " .. _("Details"),
        callback = function()
          UIManager:close(dialog)

          Trapper:wrap(function()
            local onReturnCallback = function()
              Trapper:wrap(function()
                -- Back from the details: the cached chapters will do if a
                -- refresh fails.
                self:fetchAndShow(self.manga, self.on_return_callback, true)
              end)
            end
            if MangaInfoWidget:fetchAndShow(self.manga, onReturnCallback, true) then
              UIManager:close(self)
            end
          end)
        end
      }
    },
    {
      {
        -- How pages go for this manga, also changeable while reading.
        text = Icons.FA_BOOK .. " " .. _("Reading direction") .. ": "
            .. require("ReadingDirectionDialog").shortLabel(MangaViewer[self.manga.viewer]),
        callback = function()
          UIManager:close(dialog)

          self:chooseReadingDirection()
        end
      }
    },
    {
      {
        text = Icons.SYNC .. " " .. _("Tracking"),
        callback = function()
          UIManager:close(dialog)

          self:openTrackingMenu()
        end
      }
    },
    {
      {
        text = Icons.CHECK_ALL .. " " .. _("Mark read"),
        callback = function()
          UIManager:close(dialog)

          -- Marking is local: reload the list from the backend, which
          -- works offline too, rather than refresh from the source.
          ChapterListing:openMarkDialog(self.manga, true, function()
            self:updateChapterList(true)
          end)
        end
      },
      {
        text = Icons.CHECK_ALL .. " " .. _("Mark unread"),
        callback = function()
          UIManager:close(dialog)

          ChapterListing:openMarkDialog(self.manga, false, function()
            self:updateChapterList(true)
          end)
        end
      }
    },
    {
      {
        text = Icons.RESTORE .. " " .. _("Resume"),
        callback = function()
          UIManager:close(dialog)

          self:readContinue(false)
        end
      },
      {
        -- Not the reader's NEXT: the chapter after the last one read.
        text = Icons.ANGLES_RIGHT .. " " .. _("Next after last read"),
        callback = function()
          UIManager:close(dialog)

          self:readContinue(true)
        end
      }
    },
    {
      {
        text = Icons.FA_DOWNLOAD .. " " .. _("Download unread chapters…"),
        callback = function()
          UIManager:close(dialog)

          self:onDownloadUnreadChapters()
        end
      },
      {
        text = Icons.FA_DOWNLOAD .. " " .. _("Download specific chapters…"),
        callback = function()
          UIManager:close(dialog)

          self:onDownloadSpecificChapters()
        end
      }
    }
  }

  if #self.langs >= 2 then
    table.insert(buttons, 2,
      {
        {
          text = Icons.LANG .. " " .. _("Languages"),
          callback = function()
            UIManager:close(dialog)

            self:showSelectLanguage()
          end
        }
      })
  end

  -- Add scanlator filter button if multiple scanlators exist
  if #self.available_scanlators > 1 then
    local scanlator_text = self.selected_scanlator and
        (Icons.FA_FILTER .. " " .. _("Group") .. ": " .. self.selected_scanlator) or
        Icons.FA_FILTER .. " " .. _("Filter by Group")

    table.insert(buttons, {
      {
        text = scanlator_text,
        callback = function()
          UIManager:close(dialog)
          self:showScanlatorDialog()
        end
      }
    })
  end

  dialog = ButtonDialog:new {
    buttons = buttons,
  }

  UIManager:show(dialog)
end

function ChapterListing:openTrackingMenu()
  TrackingMenu.openTrackingMenu(self.manga, function()
    self:updateChapterList(true)
  end)
end

function ChapterListing:addToLibrary()
  Trapper:wrap(function()
    local response = LoadingDialog:showAndRun(
      _("Adding to library..."),
      function()
        return Backend.addMangaToLibrary(self.manga.source.id, self.manga.id)
      end
    )

    if response.type == 'ERROR' then
      ErrorDialog:show(_("Failed to add to library") .. ": " .. response.message)
      return
    end

    self.manga.in_library = true
    self:updateItems()
    UIManager:show(InfoMessage:new {
      text = _("Added to library."),
    })
  end)
end

function ChapterListing:readContinue(nextChapter)
  local chapter_to_open = findLastRead(self.chapters)

  -- The chapter after the last one read: with nothing read yet, the first
  -- chapter itself (findLastRead gives the first one then).
  if nextChapter and chapter_to_open ~= nil and (chapter_to_open.read or chapter_to_open.last_read ~= nil) then
    chapter_to_open = self:findNeighbour(findNextChapter, chapter_to_open)
  end

  if chapter_to_open ~= nil and chapter_to_open.locked then
    UIManager:show(InfoMessage:new { text = _("Chapter is locked") })
    return
  end
  if not chapter_to_open then
    UIManager:show(InfoMessage:new { text = _("Sadly, no next chapter available! :c") })
    return
  end

  if G_reader_settings:isTrue("rakuyomi_skip_resume_confirm") then
    self:openChapterOnReader(chapter_to_open)
  else
    local confirm_dialog
    confirm_dialog = ConfirmBox:new {
      -- Whole sentences, so they can be translated.
      text = (nextChapter and _("Read the chapter after the last one you read?") or _("Resume where you left off?"))
          .. "\n" .. getChapterDisplayName(chapter_to_open),
      ok_text = _("Read"),
      cancel_text = _("Cancel"),
      ok_callback = function()
        UIManager:close(confirm_dialog)
        self:openChapterOnReader(chapter_to_open)
      end,
      cancel_callback = function()
        UIManager:close(confirm_dialog)
      end
    }
    UIManager:show(confirm_dialog)
  end
end

-- Scanlator selection dialog with persistence
function ChapterListing:showScanlatorDialog()
  local dialog
  local buttons = {}

  -- Show All option
  table.insert(buttons, {
    {
      text = self.selected_scanlator == nil and Icons.FA_CHECK .. " " .. _("Show All") or " " .. _("Show All"),
      callback = function()
        UIManager:close(dialog)
        self.selected_scanlator = nil

        Backend.setPreferredScanlator(self.manga.source.id, self.manga.id, nil)
        self._scanlator_loaded = false

        self:updateItems()
        UIManager:show(InfoMessage:new { text = _("Showing all groups"), timeout = 1 })
      end
    }
  })

  -- Individual scanlators
  for __, scanlator in ipairs(self.available_scanlators) do
    local is_selected = self.selected_scanlator == scanlator
    local text = is_selected and (Icons.FA_CHECK .. " " .. scanlator) or scanlator

    table.insert(buttons, {
      {
        text = text,
        callback = function()
          UIManager:close(dialog)
          self.selected_scanlator = scanlator

          Backend.setPreferredScanlator(self.manga.source.id, self.manga.id, scanlator)
          self._scanlator_loaded = false

          self:updateItems()
          UIManager:show(InfoMessage:new { text = _("Filtered to") .. ": " .. scanlator, timeout = 1 })
        end
      }
    })
  end

  dialog = ButtonDialog:new {
    title = _("Filter by Group"),
    buttons = buttons,
  }

  UIManager:show(dialog)
end

function ChapterListing:onDownloadUnreadChapters()
  local input_dialog
  input_dialog = InputDialog:new {
    title = _("Download unread chapters..."),
    input_type = "number",
    input_hint = _("Amount of unread chapters (default: all)"),
    description = self.selected_scanlator and
        (_("Will download from") .. ": " .. self.selected_scanlator .. "\n\n" .. _("Specify amount or leave empty for all.")) or
        _("Specify the amount of unread chapters to download") .. ", " .. _("or leave empty to download all of them."),
    buttons = {
      {
        {
          text = _("Cancel"),
          id = "close",
          callback = function()
            UIManager:close(input_dialog)
          end,
        },
        {
          text = _("Download"),
          is_enter_default = true,
          callback = function()
            UIManager:close(input_dialog)

            local amount = nil
            if input_dialog:getInputText() ~= '' then
              amount = tonumber(input_dialog:getInputText())

              if amount == nil then
                ErrorDialog:show(_("Invalid amount of chapters!"))

                return
              end
            end

            -- Use scanlator-aware download
            local job = self:createDownloadJob(amount)
            if job then
              ---@diagnostic disable-next-line: undefined-field
              local dialog = DownloadUnreadChaptersJobDialog:new({
                show_parent = self,
                job = job,
                dismiss_callback = function()
                  self:updateChapterList(true)
                end
              })

              dialog:show()
            else
              UIManager:show(InfoMessage:new {
                text = _("No unread chapters found for") .. " " .. (self.selected_scanlator or "this manga"),
                timeout = 2,
              })
            end
          end,
        },
      }
    }
  }

  UIManager:show(input_dialog)
end

function ChapterListing:createDownloadJob(amount)
  return DownloadUnreadChapters:new({
    source_id = self.manga.source.id,
    manga_id = self.manga.id,
    amount = amount,
    scanlator = self.selected_scanlator,
    langs = self.langs_selected,
  })
end

--- Opens the dialog for downloading specific chapters by number or range (e.g. "1-4, 10, 12").
--- @return nil
function ChapterListing:onDownloadSpecificChapters()
  local input_dialog
  input_dialog = InputDialog:new {
    title = _("Download specific chapters..."),
    input_type = "text",
    input_hint = _("1-4, 10, 12"),
    description = _("Download the chapters matching the given numbers or ranges, separated by commas.") ..
        "\n\n" .. _("Example: 1-4, 10, 12") .. "\n\n" ..
        _("Only chapters of the currently selected language are downloaded."),
    buttons = {
      {
        {
          text = _("Cancel"),
          id = "close",
          callback = function()
            UIManager:close(input_dialog)
          end,
        },
        {
          text = _("Download"),
          is_enter_default = true,
          callback = function()
            UIManager:close(input_dialog)

            local chapter_ranges = input_dialog:getInputText()
            if chapter_ranges == nil or chapter_ranges:match("^%s*$") then
              ErrorDialog:show(_("Enter at least one chapter number or range!"))

              return
            end

            local job = DownloadSpecificChapters:new({
              source_id = self.manga.source.id,
              manga_id = self.manga.id,
              chapter_ranges = chapter_ranges,
              langs = self.langs_selected,
            })
            if job then
              ---@diagnostic disable-next-line: undefined-field
              local dialog = DownloadUnreadChaptersJobDialog:new({
                show_parent = self,
                job = job,
                dismiss_callback = function()
                  self:updateChapterList(true)
                end
              })

              dialog:show()
            else
              UIManager:show(InfoMessage:new {
                text = _("Failed to start download. Check the chapter numbers or ranges."),
                timeout = 2,
              })
            end
          end,
        },
      }
    }
  }

  UIManager:show(input_dialog)
end

function ChapterListing:onDownloadAllChapters()
  local downloadingMessage = InfoMessage:new {
    text = _("Downloading all chapters, this will take a while…"),
  }

  UIManager:show(downloadingMessage)

  -- FIXME when the backend functions become actually async we can get rid of this probably
  UIManager:nextTick(function()
    local time = require("ui/time")
    local startTime = time.now()
    local response = Backend.downloadAllChapters(self.manga.source.id, self.manga.id)

    if response.type == 'ERROR' then
      ErrorDialog:show(response.message)

      return
    end

    local onDownloadFinished = function()
      -- FIXME I don't think mutating the chapter list here is the way to go, but it's quicker
      -- than making another call to list the chapters from the backend...
      -- this also behaves wrong when the download fails but manages to download some chapters.
      -- some possible alternatives:
      -- - return the chapter list from the backend on the `downloadAllChapters` call
      -- - biting the bullet and making the API call
      for __, chapter in ipairs(self.chapters) do
        chapter.downloaded = true
      end

      logger.info("Downloaded all chapters in ", time.to_ms(time.since(startTime)), "ms")

      self:updateItems()
    end

    local updateProgress = function() end

    local cancellationRequested = false
    local onCancellationRequested = function()
      local response_s = Backend.cancelDownloadAllChapters(self.manga.source.id, self.manga.id)
      -- FIXME is it ok to assume there are no errors here?
      assert(response_s.type == 'SUCCESS')

      cancellationRequested = true

      updateProgress()
    end

    local onCancelled = function()
      local cancelledMessage = InfoMessage:new {
        text = _("Cancelled."),
      }

      UIManager:show(cancelledMessage)
    end

    updateProgress = function()
      -- Remove any scheduled `updateProgress` calls, because we do not want this to be
      -- called again if not scheduled by ourselves. This may happen when `updateProgress` is called
      -- from another place that's not from the scheduler (eg. the `onCancellationRequested` handler),
      -- which could result in an additional `updateProgress` call that was already scheduled previously,
      -- even if we do not schedule it at the end of the method.
      UIManager:unschedule(updateProgress)
      UIManager:close(downloadingMessage)

      local response_s = Backend.getDownloadAllChaptersProgress(self.manga.source.id, self.manga.id)
      if response_s.type == 'ERROR' then
        ErrorDialog:show(response_s.message)

        return
      end

      local downloadProgress = response_s.body

      local messageText = nil
      local isCancellable = false
      if downloadProgress.type == "INITIALIZING" then
        messageText = _("Downloading all chapters, this will take a while…")
      elseif downloadProgress.type == "FINISHED" then
        onDownloadFinished()

        return
      elseif downloadProgress.type == "CANCELLED" then
        onCancelled()

        return
      elseif cancellationRequested then
        messageText = _("Waiting for download to be cancelled…")
      elseif downloadProgress.type == "PROGRESSING" then
        messageText = _("Downloading all chapters, this will take a while… (") ..
            downloadProgress.downloaded .. "/" .. downloadProgress.total .. ")." ..
            "\n\n" ..
            _("Tap outside this message to cancel.")

        isCancellable = true
      else
        logger.err("unexpected download progress message", downloadProgress)

        error("unexpected download progress message")
      end

      downloadingMessage = InfoMessage:new {
        text = messageText,
        dismissable = isCancellable,
      }

      -- Override the default `onTapClose`/`onAnyKeyPressed` actions
      if isCancellable then
        local originalOnTapClose = downloadingMessage.onTapClose
        downloadingMessage.onTapClose = function(messageSelf)
          onCancellationRequested()

          originalOnTapClose(messageSelf)
        end

        local originalOnAnyKeyPressed = downloadingMessage.onAnyKeyPressed
        downloadingMessage.onAnyKeyPressed = function(messageSelf)
          onCancellationRequested()

          originalOnAnyKeyPressed(messageSelf)
        end
      end
      UIManager:show(downloadingMessage)

      UIManager:scheduleIn(1, updateProgress)
    end

    UIManager:scheduleIn(1, updateProgress)
  end)
end

return ChapterListing
