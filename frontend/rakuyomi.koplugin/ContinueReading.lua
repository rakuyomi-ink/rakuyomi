local ConfirmBox = require("widgets/MangaConfirm")
local DataStorage = require("datastorage")
local InfoMessage = require("widgets/MangaNotice")
local LuaSettings = require("luasettings")
local Trapper = require("ui/trapper")
local UIManager = require("ui/uimanager")
local md5 = require("ffi/sha2").md5
local _ = require("gettext+")

local Backend = require("Backend")
local ChapterListing = require("ChapterListing")
local ErrorDialog = require("ErrorDialog")
local LoadingDialog = require("LoadingDialog")
local filterChaptersByLang = require("utils/filterChaptersByLang")
local findLastRead = require("utils/findLastRead")
local getChapterDisplayName = require("utils/getChapterDisplayName")

--- Opens the chapter a manga should be resumed from: the one after the last
--- read chapter, in the languages chosen for that manga.
--- Shared by the library and the home screen so both resume the same way.
local ContinueReading = {}

--- @class ContinueReadingOptions
--- @field on_return fun()|nil Called when the reader is closed and the chapter list returns.
--- @field on_opened fun()|nil Called once the chapter is open in the reader.
--- @field page number|nil Page of the chapter list to start on.

--- @param manga Manga
--- @param options ContinueReadingOptions|nil
function ContinueReading.open(manga, options)
  options = options or {}

  Trapper:wrap(function()
    local response = LoadingDialog:showAndRun(_("Finding next chapter..."), function()
      return Backend.listCachedChapters(manga.source.id, manga.id)
    end)

    if response.type == 'ERROR' then
      ErrorDialog:show(response.message)
      return
    end

    local chapter_results = response.body
    if #chapter_results == 0 then
      ErrorDialog:show(_("No chapters found for this manga."))
      return
    end

    local langs_set = {}
    local langs_list = {}
    for __, chapter in ipairs(chapter_results) do
      local lang = chapter.lang or "unknown"
      if not langs_set[lang] then
        langs_set[lang] = true
        table.insert(langs_list, lang)
      end
    end

    local chapters
    -- Load / initialize language preferences only when it matters (2+ langs)
    if #langs_list >= 2 then
      table.sort(langs_list)

      local key = md5(manga.source.id .. "/" .. manga.id) .. "_lang"
      local langs_selected = LuaSettings:open(DataStorage:getSettingsDir() .. "/rakuyomi_lang.lua"):readSetting(key, {})
      -- If no preferences are set, default to selecting all available languages
      if not langs_selected or #langs_selected == 0 then
        langs_selected = langs_list
      end

      chapters = filterChaptersByLang(chapter_results, langs_selected)
    else
      chapters = chapter_results
    end

    local chapter_to_open = findLastRead(chapters)
    if not chapter_to_open then
      UIManager:show(InfoMessage:new { text = _("Sadly, no next chapter available! :c") })
      return
    end
    -- As in the chapter list: a locked chapter cannot be downloaded.
    if chapter_to_open.locked then
      UIManager:show(InfoMessage:new { text = _("Chapter is locked") })
      return
    end

    local function openContinueReading()
      local response_s = Backend.getSettings()
      if response_s.type == 'ERROR' then
        ErrorDialog:show(response_s.message)
        return
      end

      local settings = response_s.body

      local onReturnCallback = options.on_return or function() end
      local temp_listing = ChapterListing:new {
        manga = manga,
        chapter_sorting_mode = settings.chapter_sorting_mode,
        on_return_callback = onReturnCallback,
        covers_fullscreen = true,
        page = options.page,
        preload_count = settings.preload_chapters
      }
      temp_listing.on_return_callback = onReturnCallback
      temp_listing.chapters = chapters
      temp_listing:openChapterOnReader(chapter_to_open, nil, function()
        if options.on_opened then
          options.on_opened()
        end
      end)
    end

    if G_reader_settings:isTrue("rakuyomi_skip_resume_confirm") then
      openContinueReading()
    else
      local confirm_dialog
      confirm_dialog = ConfirmBox:new {
        text = _("Resume reading with:") .. "\n" .. getChapterDisplayName(chapter_to_open) .. "?",
        ok_text = _("Read"),
        cancel_text = _("Cancel"),
        ok_callback = function()
          UIManager:close(confirm_dialog)
          openContinueReading()
        end,
        cancel_callback = function()
          UIManager:close(confirm_dialog)
        end
      }
      UIManager:show(confirm_dialog)
    end
  end)
end

return ContinueReading
