local BD = require("ui/bidi")
local CenterContainer = require("ui/widget/container/centercontainer")
local Device = require("device")
local FrameContainer = require("ui/widget/container/framecontainer")
local Geom = require("ui/geometry")
local GestureRange = require("ui/gesturerange")
local HorizontalGroup = require("ui/widget/horizontalgroup")
local HorizontalSpan = require("ui/widget/horizontalspan")
local IconWidget = require("ui/widget/iconwidget")
local InputContainer = require("ui/widget/container/inputcontainer")
local LeftContainer = require("ui/widget/container/leftcontainer")
local TextBoxWidget = require("ui/widget/textboxwidget")
local Trapper = require("ui/trapper")
local UIManager = require("ui/uimanager")
local VerticalGroup = require("ui/widget/verticalgroup")
local logger = require("logger")
local Screen = Device.screen
local _ = require("gettext+")
local T = require("ffi/util").template

local Backend = require("Backend")
local ChapterListing = require("ChapterListing")
local ContinueReading = require("ContinueReading")
local ErrorDialog = require("ErrorDialog")
local Icons = require("Icons")
local LibraryView = require("LibraryView")
local MangaNotes = require("MangaNotes")
local NotificationView = require("NotificationView")
local Style = require("widgets/MangaStyle")
local keepAboveHomescreen = require("utils/keepAboveHomescreen")
local timeAgo = require("utils/timeAgo")

local px = Style.px

--- The redesigned start screen of rakuyomi: a title bar, the manga you were
--- last reading, tabs for your reading statuses and categories, and your
--- manga as compact rows, a page at a time.
---
--- It offers everything the classic library does: the ☰ menu and the
--- long-press menu on a manga are the classic library's own, and every
--- screen that returns to "the library" returns here while this is the
--- start screen (see LibraryView:fetchAndShow).
local MangaHome = InputContainer:extend {
  name = "rakuyomi_home",
  covers_fullscreen = true,
  --- @type "reading"|"plan"|"done"|"categories"
  tab = "reading",
  page = 1,
  --- The category open inside the Categories tab, or nil for the list of categories.
  --- @type { kind: "playlist"|"status", id: number, name: string }|nil
  category = nil,
  --- Text from "Search favorites": only manga whose title contains it are shown.
  --- @type string|nil
  keyword = nil,
  --- A manga to show the page of, once: the one you just came back from.
  --- @type { id: string, source_id: string }|nil
  focus = nil,
}

-- The reading statuses never change while KOReader runs, so they are asked
-- for once.
local status_ids_cache = nil

-- Reading statuses as rakuyomi's server names them.
local STATUS_READING = "Reading"
local STATUS_UNREAD = "Unread"
local STATUS_COMPLETED = "Completed"
-- Statuses that have no tab of their own and are listed under Categories.
local STATUSES_IN_CATEGORIES = { "On Hold", "Dropped" }

local TABS = {
  { id = "reading", label = _("READING") },
  { id = "plan", label = _("PLAN TO READ") },
  { id = "done", label = _("DONE") },
  { id = "categories", label = _("CATEGORIES") },
}

-- Heights from the mock, in 300 ppi pixels.
local TAB_HEIGHT = px(84)
local ROW_HEIGHT = px(140)
local ROW_COVER_W = px(78)
local ROW_COVER_H = px(112)
local CONTINUE_COVER_W = px(132)
local CONTINUE_COVER_H = px(190)

--- The home on screen, so a new one can replace it instead of piling up.
local shown_home = nil

--- Where the home was (tab, page, category, keyword) when a manga was last
--- opened from it, so HOME in the reader can come back there.
local last_state = nil

--- @param manga Manga
local function mangaKey(manga)
  return (manga.source and manga.source.id or "") .. "\0" .. manga.id
end

--- Most recently read first, then by title.
local function sortMangas(mangas)
  table.sort(mangas, function(a, b)
    local a_read, b_read = a.last_read or 0, b.last_read or 0
    if a_read ~= b_read then
      return a_read > b_read
    end
    return (a.title or ""):lower() < (b.title or ""):lower()
  end)
  return mangas
end

--- Highest rating first; unrated manga after, most recently read first.
local function sortByRating(mangas)
  sortMangas(mangas)
  local rating_of = {}
  for i, manga in ipairs(mangas) do
    rating_of[manga] = { rating = MangaNotes.get(manga).rating or 0, order = i }
  end
  table.sort(mangas, function(a, b)
    if rating_of[a].rating ~= rating_of[b].rating then
      return rating_of[a].rating > rating_of[b].rating
    end
    return rating_of[a].order < rating_of[b].order
  end)
  return mangas
end


--- "read 3 days ago", or "read just now".
local function readAgo(timestamp)
  return T(_("read %1"), timeAgo(timestamp))
end

--- Reads a list from the server, showing the error and returning an empty
--- list when it fails.
local last_error_shown = 0

local function fetchList(request)
  local response = request()
  if response.type == "ERROR" then
    -- One screen asks for several lists; when the server is down they all
    -- fail at once, and one message is enough.
    if os.time() - last_error_shown > 3 then
      last_error_shown = os.time()
      ErrorDialog:show(response.message)
    end
    return {}
  end
  return response.body or {}
end

--- Keeps the manga whose title contains `keyword`, ignoring case, the same
--- match as the classic library's "Search favorites".
local function filterByKeyword(mangas, keyword)
  local query = keyword and keyword:match("^%s*(.-)%s*$"):lower() or ""
  if query == "" then
    return mangas
  end
  local result = {}
  for __, manga in ipairs(mangas) do
    if (manga.title or ""):lower():find(query, 1, true) then
      table.insert(result, manga)
    end
  end
  return result
end

-- ---------------------------------------------------------------------------
-- Opening
-- ---------------------------------------------------------------------------

--- True while you are visiting the classic library. A visit lasts until you
--- close it: rakuyomi always starts on this home, so classic can never take
--- over as the start screen.
local visiting_classic = false

--- Whether screens that go back to "the library" go back to this home,
--- rather than to the classic library you are visiting.
function MangaHome.isStartScreen()
  return not visiting_classic
end

--- Opens the classic library for one visit.
function MangaHome.visitClassic()
  visiting_classic = true
  LibraryView:fetchAndShow(nil, nil, {})
end

--- Ends a visit to the classic library.
function MangaHome.leaveClassic()
  visiting_classic = false
end

--- Shows the home, replacing the one on screen if there is one.
--- @param state table|nil tab, page, category, keyword, or playlist (a category to open)
function MangaHome.show(state)
  state = state or {}
  local home_state = {
    tab = state.tab,
    page = state.page,
    category = state.category,
    keyword = state.keyword,
    focus = state.focus,
  }
  if state.playlist then
    home_state.tab = "categories"
    home_state.category = { kind = "playlist", id = state.playlist.id, name = state.playlist.name }
  end

  if shown_home then
    UIManager:close(shown_home)
  end
  LibraryView:cancelServerKill()
  shown_home = MangaHome:new(home_state)
  UIManager:show(shown_home)
end

--- Opens rakuyomi's start screen: this home, or the classic library.
--- @param options table|nil options for the classic library
function MangaHome.open(options)
  -- The start screen is always this home. The old "start with the classic
  -- library" setting is removed, so it cannot bring classic back.
  visiting_classic = false
  if G_reader_settings:has("rakuyomi_classic_library") then
    G_reader_settings:delSetting("rakuyomi_classic_library")
  end
  -- Brings KOReader's sleep screen settings up to date with this version.
  require("SleepScreen").apply()
  if MangaHome.isStartScreen() then
    local focus
    if options and options.focus_manga_id then
      focus = { id = options.focus_manga_id, source_id = options.focus_manga_source_id }
    end
    MangaHome.show({ focus = focus })
  else
    LibraryView:fetchAndShow(nil, nil, options)
  end
end

function MangaHome:init()
  self.dimen = Geom:new { x = 0, y = 0, w = Screen:getWidth(), h = Screen:getHeight() }
  if Device:hasKeys() then
    self.key_events = { GoBack = { { Device.input.group.Back } } }
  end
  self.ges_events = {
    Swipe = { GestureRange:new { ges = "swipe", range = function() return self.dimen end } },
  }
  -- Lists from the server, by tab or category. Each is asked for once; page
  -- turns and redraws use what is here, and refresh(true) asks again.
  self.lists = {}
  self:loadStatuses()
  self:loadNotificationCount()
  self:build()
end

-- ---------------------------------------------------------------------------
-- Data
-- ---------------------------------------------------------------------------

--- Learns the server's id for each reading status by its name.
function MangaHome:loadStatuses()
  if not status_ids_cache then
    local ids = {}
    for __, status in ipairs(fetchList(Backend.getReadingStatuses)) do
      ids[status.name] = status.id
    end
    -- An empty answer (the server failed) is not kept, so it is asked again.
    if next(ids) then
      status_ids_cache = ids
    end
    self.status_ids = ids
    return
  end
  self.status_ids = status_ids_cache
end

function MangaHome:loadNotificationCount()
  local response = Backend.getCountNotification()
  self.notification_count = (response.type ~= "ERROR" and tonumber(response.body)) or 0
end

--- A list from the server, asked for once per key.
function MangaHome:cached(key, request)
  if self.lists[key] == nil then
    self.lists[key] = fetchList(request)
  end
  return self.lists[key]
end

function MangaHome:library()
  return self:cached("library", Backend.getMangasInLibrary)
end

function MangaHome:mangasWithStatus(name)
  local id = self.status_ids[name]
  if not id then
    return {}
  end
  return self:cached("status:" .. name, function() return Backend.getMangasByStatus({ id }) end)
end

--- Reading: manga marked Reading, plus manga in your library with no status
--- yet, so nothing you added is hidden. Three requests in all.
function MangaHome:readingMangas()
  local other_ids = {}
  for name, id in pairs(self.status_ids) do
    if name ~= STATUS_READING then
      table.insert(other_ids, id)
    end
  end
  local with_other_status = {}
  if #other_ids > 0 then
    local others = self:cached("status:others", function() return Backend.getMangasByStatus(other_ids) end)
    for __, manga in ipairs(others) do
      with_other_status[mangaKey(manga)] = true
    end
  end

  local result, seen = {}, {}
  for __, manga in ipairs(self:mangasWithStatus(STATUS_READING)) do
    seen[mangaKey(manga)] = true
    table.insert(result, manga)
  end
  for __, manga in ipairs(self:library()) do
    local key = mangaKey(manga)
    if not seen[key] and not with_other_status[key] then
      seen[key] = true
      table.insert(result, manga)
    end
  end
  return result
end

--- The manga of the open tab or category, sorted, or nil on the list of
--- categories. A new table each time, so it can be filtered freely.
--- @return Manga[]|nil
function MangaHome:currentMangas()
  local mangas
  if self.tab == "reading" then
    mangas = self:readingMangas()
  elseif self.tab == "plan" then
    mangas = self:mangasWithStatus(STATUS_UNREAD)
  elseif self.tab == "done" then
    -- Finished manga: your best rated first.
    return sortByRating({ unpack(self:mangasWithStatus(STATUS_COMPLETED)) })
  elseif self.category and self.category.kind == "playlist" then
    local id = self.category.id
    mangas = self:cached("playlist:" .. id, function() return Backend.getMangasInPlaylist(id) end)
  elseif self.category then
    mangas = self:mangasWithStatus(self.category.name)
  else
    return nil
  end
  return sortMangas({ unpack(mangas) })
end

--- The categories: a row to make a new one, your own categories, then the
--- statuses without a tab.
function MangaHome:categories()
  local result = { { kind = "new", name = _("+ NEW CATEGORY") } }
  for __, playlist in ipairs(self:cached("playlists", Backend.getPlaylists)) do
    table.insert(result, { kind = "playlist", id = playlist.id, name = playlist.name })
  end
  for __, name in ipairs(STATUSES_IN_CATEGORIES) do
    if self.status_ids[name] then
      table.insert(result, { kind = "status", id = self.status_ids[name], name = name })
    end
  end
  return result
end

--- The manga read most recently in your library.
function MangaHome:lastReadManga()
  local latest
  for __, manga in ipairs(self:library()) do
    if manga.last_read and (not latest or manga.last_read > latest.last_read) then
      latest = manga
    end
  end
  return latest
end

-- ---------------------------------------------------------------------------
-- The classic library's features
-- ---------------------------------------------------------------------------

--- A stand-in for the classic library, so its menus and dialogs work from
--- here unchanged. Where they would reopen the library they reopen this home
--- (LibraryView:fetchAndShow does that), and where they would close it or
--- redraw its list they close or redraw this home.
function MangaHome:classic()
  local home = self
  local playlist = (self.category and self.category.kind == "playlist")
    and { id = self.category.id, name = self.category.name } or nil
  local proxy = setmetatable({
    page = 1,
    current_playlist = playlist,
    mangas_raw = self.all_mangas or {},
    mangas = self.all_mangas or {},
    favorite_search_keyword = self.keyword,
    active_status_filter = {},
    count_notify = self.notification_count,
    show_parent = self,
    dimen = self.dimen,
  }, { __index = LibraryView })

  function proxy.onClose(_proxy, no_exit)
    UIManager:close(home)
    if shown_home == home then
      shown_home = nil
    end
    if not no_exit then
      LibraryView.stopServerWhenIdle()
      -- Leaving rakuyomi: no screen of it draws a cover any more.
      Style.clearCoverCache()
    end
  end

  -- "Search favorites" and "Mark read" redraw the classic list; here they
  -- redraw the home, keeping the search text.
  -- Marking read changes the manga in the lists already loaded, and ratings
  -- and notes are kept on the device, so no list is asked for again. The page
  -- stays unless the search text changed.
  function proxy.updateItems(the_proxy)
    local keyword = the_proxy.favorite_search_keyword
    if keyword ~= home.keyword then
      home.keyword = keyword
      home.page = 1
    end
    home:redraw()
  end

  function proxy.patchTitleBar() end

  -- A new status moves the manga to another tab: ask the server again.
  function proxy.onStatusChanged()
    home:refresh()
  end

  -- Menus that go back "to the library" (remove, refresh, details, search,
  -- settings...) come back to this home as it was: the same tab, page,
  -- category and search, not READING, page 1.
  function proxy.fetchAndShow(_proxy, target_playlist, on_after_open)
    local state = { tab = home.tab, page = home.page, category = home.category, keyword = home.keyword }
    if target_playlist then
      state.playlist = target_playlist
    end
    MangaHome.show(state)
    if on_after_open then
      on_after_open()
    end
  end

  return proxy
end

-- ---------------------------------------------------------------------------
-- Actions
-- ---------------------------------------------------------------------------

function MangaHome:onScreenResize()
  self.dimen = Geom:new { x = 0, y = 0, w = Screen:getWidth(), h = Screen:getHeight() }
  self:redraw()
  return false
end

--- A rotation asked for while the home is on top: KOReader's file manager
--- below never gets it, so it is passed on here.
function MangaHome:onSetRotationMode(mode)
  if Style.rotate(mode) then
    self.dimen = Geom:new { x = 0, y = 0, w = Screen:getWidth(), h = Screen:getHeight() }
    self:redraw()
    UIManager:setDirty("all", "full")
  end
  return true
end

--- Draws again from the lists already loaded: no server requests.
function MangaHome:redraw()
  self:build()
  UIManager:setDirty(self, function() return "ui", self.dimen end)
end

--- Asks the server for everything again, then draws.
function MangaHome:refresh()
  self.lists = {}
  self:loadNotificationCount()
  self:redraw()
end

function MangaHome:onClose()
  self:classic():onClose(false)
  return true
end

--- The Back key steps back like the arrow in the title bar: out of a search,
--- then out of a category, and only then out of rakuyomi.
function MangaHome:onGoBack()
  if self.keyword and self.keyword ~= "" then
    self:clearKeyword()
  elseif self.category then
    self:openCategory(nil)
  else
    self:onClose()
  end
  return true
end

--- Opens the home where it was when a manga was last opened from it (or on
--- its first tab), showing the page that holds `focus`.
--- @param focus { id: string, source_id: string }|nil
function MangaHome.goHome(focus)
  local state = {}
  for key, value in pairs(last_state or {}) do
    state[key] = value
  end
  state.focus = focus
  -- A search is over once you leave it: the manga may not match it.
  state.keyword = nil
  -- Like MangaHome.open: the home, never the classic library.
  visiting_classic = false
  MangaHome.show(state)
end

--- Reopens the home where it is now, for screens that return to it.
function MangaHome:reopenCallback()
  local state = { tab = self.tab, page = self.page, category = self.category, keyword = self.keyword }
  last_state = state
  return function()
    MangaHome.show(state)
  end
end

--- Tapping a manga does what the "tap manga" setting says, as in the classic
--- library: open its chapters, or continue reading it.
function MangaHome:openManga(manga)
  if G_reader_settings:readSetting("rakuyomi_tap_manga_action", "chapter_list") == "continue_reading" then
    self:continueReading(manga)
    return
  end
  local reopen = self:reopenCallback()
  Trapper:wrap(function()
    if ChapterListing:fetchAndShow(manga, reopen, true) then
      self:classic():onClose(true)
    end
  end)
end

function MangaHome:continueReading(manga)
  ContinueReading.open(manga, {
    on_return = self:reopenCallback(),
    on_opened = function() self:classic():onClose(true) end,
  })
end

function MangaHome:openMangaMenu(manga)
  self:classic():onContextMenuChoice({ manga = manga })
end

function MangaHome:openNotifications()
  local reopen = self:reopenCallback()
  Trapper:wrap(function()
    if NotificationView:fetchAndShow(reopen) then
      self:classic():onClose(true)
    end
  end)
end

function MangaHome:selectTab(tab)
  self.tab = tab
  self.page = 1
  self.category = nil
  self:redraw()
end

function MangaHome:openCategory(category)
  self.category = category
  self.page = 1
  self:redraw()
end

function MangaHome:clearKeyword()
  self.keyword = nil
  self.page = 1
  self:redraw()
end

function MangaHome:turnPage(delta)
  self:goToPage(self.page + delta)
end

function MangaHome:goToPage(target)
  if target < 1 or target > self.page_count or target == self.page then
    return
  end
  self.page = target
  self:redraw()
end

--- Swipe left for the next page, right for the previous one (mirrored in
--- right-to-left languages).
function MangaHome:onSwipe(_arg, ges)
  local direction = BD.flipDirectionIfMirroredUILayout(ges.direction)
  if direction == "west" then
    self:turnPage(1)
    return true
  elseif direction == "east" then
    self:turnPage(-1)
    return true
  end
end

-- ---------------------------------------------------------------------------
-- Drawing
-- ---------------------------------------------------------------------------

function MangaHome:buildTitleBar(width)
  local bell = Style.textButton {
    text = Icons.FA_BELL .. (self.notification_count > 0 and (" " .. self.notification_count) or ""),
    width = self.notification_count > 0 and px(130) or Style.BUTTON,
    height = Style.BUTTON,
    size = 28,
    on_tap = function() self:openNotifications() end,
  }
  local buttons = {
    bell,
    Style.iconButton { icon = "appbar.search", on_tap = function() self:classic():openSearchMangasDialog() end },
    Style.iconButton { icon = "appbar.menu", on_tap = function() self:classic():openMenu() end },
    -- Kindles without a Back key have no other way out of rakuyomi.
    Style.iconButton { icon = "close", on_tap = function() self:onClose() end },
  }
  if self.keyword and self.keyword ~= "" then
    return Style.titleBar {
      width = width,
      label = "\u{201C}" .. self.keyword .. "\u{201D}",
      on_back = function() self:clearKeyword() end,
      buttons = buttons,
    }
  elseif self.category then
    return Style.titleBar {
      width = width,
      label = self.category.name,
      on_back = function() self:openCategory(nil) end,
      buttons = buttons,
    }
  end
  return Style.titleBar { width = width, buttons = buttons }
end

--- @param manga Manga
function MangaHome:buildCover(manga, w, h)
  return Style.cover(manga.manga_cover, manga.title, w, h)
end

function MangaHome:buildContinue(width, manga)
  local inner_w = width - 2 * Style.MARGIN - Style.SHADOW
  local padding = px(18)
  local go_size = px(96)
  local text_w = inner_w - 2 * Style.BORDER - 2 * padding - CONTINUE_COVER_W - go_size - 2 * px(24)

  local details = VerticalGroup:new {
    align = "left",
    Style.text { text = manga.title or "", size = 36, bold = true, max_width = text_w },
    Style.vspace(px(10)),
    Style.text {
      text = (manga.source and manga.source.name or "") .. " · " .. readAgo(manga.last_read),
      size = 24,
      color = Style.SUBTLE,
      max_width = text_w,
    },
    Style.vspace(px(10)),
    Style.text { text = _("Tap to pick up where you left off"), size = 22, color = Style.SUBTLE, max_width = text_w },
  }

  local go = FrameContainer:new {
    bordersize = 0,
    padding = 0,
    background = Style.INK,
    CenterContainer:new {
      dimen = Geom:new { w = go_size, h = go_size },
      IconWidget:new { icon = "chevron.right", width = Style.ICON, height = Style.ICON, invert = true },
    },
  }

  local body_h = CONTINUE_COVER_H + 2 * padding
  local body = HorizontalGroup:new {
    align = "center",
    HorizontalSpan:new { width = padding },
    self:buildCover(manga, CONTINUE_COVER_W, CONTINUE_COVER_H),
    HorizontalSpan:new { width = px(24) },
    LeftContainer:new { dimen = Geom:new { w = text_w, h = body_h }, details },
    HorizontalSpan:new { width = px(24) },
    go,
    HorizontalSpan:new { width = padding },
  }

  local panel = Style.panel(body, inner_w, body_h + 2 * Style.BORDER)
  return VerticalGroup:new {
    align = "left",
    Style.vspace(px(26)),
    HorizontalGroup:new {
      HorizontalSpan:new { width = Style.MARGIN },
      VerticalGroup:new {
        align = "left",
        Style.text { text = _("CONTINUE READING"), size = 24, bold = true },
        Style.vspace(px(14)),
        Style.tappable(panel, function() self:continueReading(manga) end, function() self:openMangaMenu(manga) end),
      },
    },
    Style.vspace(px(22)),
  }
end

function MangaHome:buildTabs(width)
  local inner_w = width - 2 * Style.MARGIN
  local tab_w = math.floor(inner_w / #TABS)
  local row = HorizontalGroup:new { align = "center" }
  for i, tab in ipairs(TABS) do
    local w = (i == #TABS) and (inner_w - tab_w * (#TABS - 1)) or tab_w
    table.insert(row, Style.textButton {
      text = tab.label,
      width = w,
      height = TAB_HEIGHT,
      dark = (self.tab == tab.id),
      size = 24,
      on_tap = function() self:selectTab(tab.id) end,
    })
  end
  return VerticalGroup:new {
    align = "left",
    Style.vspace(px(6)),
    HorizontalGroup:new { HorizontalSpan:new { width = Style.MARGIN }, row },
  }
end

function MangaHome:buildMangaRow(manga, inner_w)
  local tag
  if manga.unread_chapters_count and manga.unread_chapters_count > 0 then
    tag = Style.tag(manga.unread_chapters_count .. " " .. _("UNREAD"))
  end
  local cover_w = ROW_COVER_W + px(5)
  local tag_w = tag and (tag:getSize().w + px(22)) or 0
  local text_w = inner_w - cover_w - px(22) - tag_w

  local notes = MangaNotes.get(manga)
  local sub_parts = {}
  if notes.rating then
    table.insert(sub_parts, MangaNotes.stars(notes.rating))
  end
  if notes.note then
    table.insert(sub_parts, "\u{270E} " .. notes.note)
  else
    table.insert(sub_parts, manga.source and manga.source.name or "")
    if manga.last_read then
      table.insert(sub_parts, readAgo(manga.last_read))
    end
  end

  local row = HorizontalGroup:new {
    align = "center",
    self:buildCover(manga, ROW_COVER_W, ROW_COVER_H),
    HorizontalSpan:new { width = px(5) + px(22) },
    VerticalGroup:new {
      align = "left",
      Style.text { text = manga.title or "", size = 32, bold = true, max_width = text_w },
      Style.vspace(px(6)),
      Style.text { text = table.concat(sub_parts, " · "), size = 24, color = Style.SUBTLE, max_width = text_w },
    },
  }
  local line = HorizontalGroup:new {
    align = "center",
    LeftContainer:new { dimen = Geom:new { w = inner_w - tag_w, h = ROW_HEIGHT - Style.RULE }, row },
  }
  if tag then
    table.insert(line, HorizontalSpan:new { width = px(22) })
    table.insert(line, tag)
  end
  return Style.tappable(
    VerticalGroup:new { align = "left", line, Style.rule(inner_w) },
    function() self:openManga(manga) end,
    function() self:openMangaMenu(manga) end
  )
end

function MangaHome:buildCategoryRow(category, inner_w)
  local label
  if category.kind == "new" then
    label = _("Group your manga your way")
  elseif category.kind == "status" then
    label = _("Reading status")
  else
    label = _("Category · hold to rename or delete")
  end
  local line = LeftContainer:new {
    dimen = Geom:new { w = inner_w, h = ROW_HEIGHT - Style.RULE },
    VerticalGroup:new {
      align = "left",
      Style.text { text = category.name, size = 32, bold = true, max_width = inner_w },
      Style.vspace(px(6)),
      Style.text { text = label, size = 24, color = Style.SUBTLE, max_width = inner_w },
    },
  }
  local on_tap, on_hold
  if category.kind == "new" then
    on_tap = function() self:createCategory() end
  else
    on_tap = function() self:openCategory(category) end
    if category.kind == "playlist" then
      on_hold = function() self:editCategory(category) end
    end
  end
  return Style.tappable(VerticalGroup:new { align = "left", line, Style.rule(inner_w) }, on_tap, on_hold)
end

function MangaHome:createCategory()
  require("PlaylistDialog").openCreateDialog(function() self:refresh() end)
end

--- Rename or delete one of your categories.
function MangaHome:editCategory(category)
  local PlaylistDialog = require("PlaylistDialog")
  local ButtonDialog = require("widgets/MangaMenu")
  local playlist = { id = category.id, name = category.name }
  local dialog
  dialog = ButtonDialog:new {
    title = category.name,
    buttons = {
      { {
        text = _("Rename"),
        callback = function()
          UIManager:close(dialog)
          PlaylistDialog.openRenameDialog(playlist, function() self:refresh() end)
        end,
      } },
      { {
        text = _("Delete"),
        callback = function()
          UIManager:close(dialog)
          PlaylistDialog.openDeleteConfirm(playlist, function() self:refresh() end)
        end,
      } },
    },
  }
  UIManager:show(dialog)
end

function MangaHome:buildEmpty(inner_w, height)
  local text
  if self.keyword and self.keyword ~= "" then
    text = _("No manga here match your search. Tap the back arrow to show all.")
  elseif self.tab == "categories" and not self.category then
    text = _("No categories yet. Tap + NEW CATEGORY to make one.")
  else
    text = _("Nothing here yet. Use search to find manga and add them to your library.")
  end
  return CenterContainer:new {
    dimen = Geom:new { w = inner_w, h = height },
    TextBoxWidget:new {
      text = text,
      face = Style.face(26),
      width = inner_w - px(40),
      alignment = "center",
    },
  }
end

function MangaHome:buildPager(width)
  return Style.pager {
    width = width,
    page = self.page,
    page_count = self.page_count,
    on_go = function(page) self:goToPage(page) end,
  }
end

function MangaHome:build()
  local width, height = self.dimen.w, self.dimen.h
  local inner_w = width - 2 * Style.MARGIN

  -- The rows: manga, or categories on the Categories tab's first level.
  local mangas = self:currentMangas()
  -- Favorites search always searches the whole list, not an earlier result.
  self.all_mangas = mangas
  if mangas then
    mangas = filterByKeyword(mangas, self.keyword)
  end
  local items = mangas or self:categories()

  local bar = self:buildTitleBar(width)
  local last = (not self.category and not self.keyword) and self:lastReadManga() or nil
  local continue = last and self:buildContinue(width, last) or nil
  local tabs = self:buildTabs(width)

  -- The pager's height does not depend on the page numbers, so measure a
  -- first version to know how much room the rows get.
  self.page_count = self.page_count or 1
  local pager_h = self:buildPager(width):getSize().h

  local used = bar:getSize().h + (continue and continue:getSize().h or 0) + tabs:getSize().h + pager_h + px(14)
  local rows_h = math.max(ROW_HEIGHT, height - used)
  local per_page = math.max(1, math.floor(rows_h / ROW_HEIGHT))

  self.page_count = math.max(1, math.ceil(#items / per_page))
  -- Coming back from a manga: show the page it is on, once.
  if self.focus and mangas then
    for i, manga in ipairs(items) do
      if manga.id == self.focus.id and (not self.focus.source_id or manga.source.id == self.focus.source_id) then
        self.page = math.ceil(i / per_page)
        break
      end
    end
    self.focus = nil
  end
  self.page = math.min(math.max(1, self.page), self.page_count)

  local list = VerticalGroup:new { align = "left" }
  if #items == 0 then
    table.insert(list, self:buildEmpty(inner_w, rows_h))
  else
    local first = (self.page - 1) * per_page + 1
    for i = first, math.min(#items, first + per_page - 1) do
      if mangas then
        table.insert(list, self:buildMangaRow(items[i], inner_w))
      else
        table.insert(list, self:buildCategoryRow(items[i], inner_w))
      end
    end
  end

  -- Fill the rest of the area so the rows sit at the top. The group lays
  -- itself out when first measured, so it must lay out again after this.
  local list_h = list:getSize().h
  if list_h < rows_h then
    table.insert(list, Style.vspace(rows_h - list_h))
    list:resetLayout()
  end

  local screen = VerticalGroup:new { align = "left", bar }
  if continue then
    table.insert(screen, continue)
  end
  table.insert(screen, tabs)
  table.insert(screen, Style.vspace(px(14)))
  table.insert(screen, HorizontalGroup:new { HorizontalSpan:new { width = Style.MARGIN }, list })
  table.insert(screen, self:buildPager(width))

  -- Free the previous drawing now rather than when Lua gets round to it.
  if self[1] and self[1].free then
    self[1]:free()
  end
  self[1] = FrameContainer:new {
    bordersize = 0,
    padding = 0,
    margin = 0,
    background = Style.PAPER,
    width = width,
    height = height,
    screen,
  }
  logger.dbg("rakuyomi home: tab", self.tab, "items", #items, "per page", per_page)
end

--- Frees what the screen drew once it closes, then collects garbage a
--- moment later, as KOReader's own cover browser does: decoded images live
--- outside Lua, so Lua's collector does not see the memory they hold.
function MangaHome:onCloseWidget()
  if self[1] and self[1].free then
    self[1]:free()
  end
  self[1] = nil
  Style.stopClock(self)
  UIManager:scheduleIn(0.2, function()
    collectgarbage()
    collectgarbage()
  end)
end

function MangaHome:onShow()
  UIManager:setDirty(self, function() return "ui", self.dimen end)
  keepAboveHomescreen(self)
  Style.startClock(self, function() self:build() end)
end

return MangaHome
