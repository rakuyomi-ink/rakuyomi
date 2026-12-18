local ReaderUI = require("apps/reader/readerui")
local Blitbuffer = require("ffi/blitbuffer")
local ReadHistory = require("readhistory")
local UIManager = require("ui/uimanager")
local WidgetContainer = require("ui/widget/container/widgetcontainer")
local ConfirmBox = require("widgets/MangaConfirm")
local Event = require("ui/event")
local Trapper = require("ui/trapper")
local logger = require("logger")
local _ = require("gettext+")
local Backend = require("Backend")
local shallow_clone = require("utils/shallowClone")
local PageOverlap = require("utils/pageOverlap")
local ScrollEnds = require("chapters/scrollEnds")
local CbzDocument = require("extensions/CbzDocument")
local InfoMessage = require("widgets/MangaNotice")
local realpath = require("ffi/util").realpath

local Testing = require('testing')

--- @class MangaReader
--- @field chapter Chapter
--- @field chapters Chapter[]
--- @field viewer MangaViewer
--- @field state_viewer boolean
--- @field on_rtl_changed fun(viewer: MangaViewer): nil
--- @field on_open_chapter fun(chapter: Chapter): nil
--- @field on_end_of_book_callback? fun(no_as_read: boolean): nil
--- @field on_beginning_of_book_callback? fun(open_at_end: boolean?): boolean|nil
--- @field on_close_book_callback? fun(Chapter): nil
--- @field on_home_callback? fun(): nil
--- @field next_chapter? Chapter
--- @field previous_chapter? Chapter
--- @field open_at_end? boolean
--- @field transition_bar? table the ChapterTransitionBar of the reader shown
--- @field path? string Path of the chapter file being displayed.
--- This is a singleton that contains a simpler interface with ReaderUI.
local MangaReader = {
  on_return_callback = nil,
  on_end_of_book_callback = nil,
  on_beginning_of_book_callback = nil,
  on_close_book_callback = nil,
  is_showing = false,
  is_switching_document = false,
}

--- @class MangaReaderOptions
--- @field path string Path to the file to be displayed.
--- @field on_return_callback fun(): nil Function to be called when the user selects "Go back to Rakuyomi".
--- @field on_end_of_book_callback fun(no_as_read: boolean): nil Function to be called when the user reaches the end of the file.
--- @field on_beginning_of_book_callback? fun(open_at_end: boolean?): boolean|nil Opens the previous chapter (on its last page when `open_at_end`); returns false when there is none.
--- @field on_rtl_changed fun(viewer: MangaViewer): nil Function to be called when the RTL setting is toggled.
--- @field on_open_chapter fun(chapter: Chapter): nil Function to be called when the user opens a chapter.
--- @field chapter Chapter The chapter being read.
--- @field chapters Chapter[] List chapters filtered by ChapterListing
--- @field viewer MangaViewer The preferred viewer mode from the source ("DefaultViewer", "Rtl", "Ltr", "Vertical", "Scroll").
--- @field state_viewer boolean The viewer set by user?
--- @field on_close_book_callback? fun(Chapter): nil Function to be called when the user closes the manga reader.
--- @field on_home_callback? fun(): nil Function to be called, once the reader is closed, when the user taps HOME.
--- @field next_chapter? Chapter The chapter after this one, shown on the end-of-chapter bar.
--- @field previous_chapter? Chapter The chapter before this one, shown on the start-of-chapter bar.
--- @field open_at_end? boolean Open on the last page (going back from the next chapter).

--- Displays the file located in `path` in the KOReader's reader.
--- If a file is already being displayed, it will be replaced.
---
--- @param options MangaReaderOptions
function MangaReader:show(options)
  self.on_return_callback = options.on_return_callback
  self.on_end_of_book_callback = options.on_end_of_book_callback
  self.on_beginning_of_book_callback = options.on_beginning_of_book_callback
  self.on_rtl_changed = options.on_rtl_changed
  self.on_open_chapter = options.on_open_chapter
  self.chapter = options.chapter
  self.chapters = options.chapters
  self.path = options.path
  CbzDocument:registerChapterFile(options.path, options.chapter)
  -- Global viewer override takes priority over per-manga/source viewer.
  local global_viewer = G_reader_settings:readSetting('rakuyomi_global_viewer')
  if global_viewer ~= nil and MangaViewer[global_viewer] ~= nil then
    self.viewer = MangaViewer[global_viewer]
  else
    self.viewer = MangaViewer[options.viewer] or MangaViewer.DefaultViewer
  end
  self.state_viewer = options.state_viewer
  self.on_close_book_callback = options.on_close_book_callback
  self.on_home_callback = options.on_home_callback
  self.next_chapter = options.next_chapter
  self.previous_chapter = options.previous_chapter
  self.open_at_end = options.open_at_end
  local c_showing = self.is_showing

  -- move set self.is_showing function Rakuyomi:init call initializeFromReaderUI maybe random call sort
  self.is_showing = true
  if c_showing and ReaderUI.instance ~= nil then
    -- if we're showing, just switch the document
    -- Defer to nextTick to avoid calling switchDocument synchronously from
    -- within an event handler chain (e.g. onEndOfBook → onGotoPageRel),
    -- which would set ReaderUI.document to nil while a pending page-turn
    -- event (from the same tap) is still being processed and tries to
    -- access self.ui.document via getChapterProgress. (issue #__)
    self.is_switching_document = true
    UIManager:nextTick(function()
      if ReaderUI.instance == nil then return end
      ReaderUI.instance:switchDocument(options.path, nil, function()
        self.is_switching_document = false
      end)
    end)
  else
    -- took this from opds reader
    UIManager:broadcastEvent(Event:new("SetupShowReader"))

    ReaderUI:showReader(options.path)
  end

  -- re set because hook end book
  self.is_showing = true
  Testing:emitEvent('manga_reader_shown')
end

--- @param ui unknown The `ReaderUI` instance we're being called from.
function MangaReader:initializeFromReaderUI(ui)
  if self.is_showing then
    self:applyReaderAppearance(ui)
    ui.menu:registerToMainMenu(MangaReader)
    self:overrideBtnFileManager(ui.menu)

    ui:registerPostInitCallback(function()
      self:hookWithPriorityOntoReaderUiEvents(ui)
    end)
  end
end

--- Applies Rakuyomi-specific reader appearance settings.
--- @private
--- @param ui unknown The currently active `ReaderUI` instance.
function MangaReader:applyReaderAppearance(ui)
  if not G_reader_settings:isTrue("rakuyomi_black_reader_background") then
    return
  end

  local view = ui.view

  view.drawPageSurround = function(reader_view, bb, x, y)
    if reader_view.dimen.h > reader_view.visible_area.h then
      bb:paintRect(x, y, reader_view.dimen.w, reader_view.state.offset.y, Blitbuffer.COLOR_BLACK)
      local bottom_margin = y + reader_view.visible_area.h + reader_view.state.offset.y
      bb:paintRect(
        x,
        bottom_margin,
        reader_view.dimen.w,
        reader_view.state.offset.y + reader_view.footer:getHeight(),
        Blitbuffer.COLOR_BLACK
      )
    end
    if reader_view.dimen.w > reader_view.visible_area.w then
      bb:paintRect(x, y, reader_view.state.offset.x, reader_view.dimen.h, Blitbuffer.COLOR_BLACK)
      bb:paintRect(
        x + reader_view.dimen.w - reader_view.state.offset.x - 1,
        y,
        reader_view.state.offset.x + 1,
        reader_view.dimen.h,
        Blitbuffer.COLOR_BLACK
      )
    end
  end

  view.drawPageBackground = function(reader_view, bb, x, y)
    bb:paintRect(x, y, reader_view.dimen.w, reader_view.dimen.h, Blitbuffer.COLOR_BLACK)
  end

  view.drawPageGap = function(reader_view, bb, x, y)
    bb:paintRect(x, y, reader_view.dimen.w, reader_view.page_gap.height, Blitbuffer.COLOR_BLACK)
  end
end

--- @private
--- @param ui unknown The currently active `ReaderUI` instance.
function MangaReader:hookWithPriorityOntoReaderUiEvents(ui)
  -- We need to reorder the `ReaderUI` children such that we are the first children,
  -- in order to receive events before all other widgets
  assert(ui.name == "ReaderUI", "expected to be inside ReaderUI")

  local eventListener = WidgetContainer:new({})
  eventListener.onCloseWidget = function()
    self:onReaderUiCloseWidget()
  end

  -- The bars at both ends of the chapter: "Chapters" and "Next chapter" on
  -- the last page, "Previous chapter" and "Chapters" on the first.
  -- Taken now, for this reader: the next chapter's names are set before
  -- this reader closes, and it may still repaint until then.
  local chapters_around = { current = self.chapter, next = self.next_chapter, previous = self.previous_chapter }
  local transition_bar = require("ChapterTransitionBar").attach(ui, {
    info = function()
      return chapters_around
    end,
    on_chapters = function()
      self:showChapterList()
    end,
    on_next = function()
      if self.is_showing and self.on_end_of_book_callback then
        -- Same as paging past the last page: marks it read, opens the next.
        self.on_end_of_book_callback(false)
      end
    end,
    on_previous = function()
      -- Same as paging back from the first page: the previous chapter, on
      -- its last page.
      self:openPreviousChapter(true)
    end,
    on_home = function()
      self:onHome()
    end,
  })
  self.transition_bar = transition_bar
  -- Paging past the last page brings the bar up first, then ends the chapter.
  eventListener.onEndOfBook = function()
    if transition_bar.showEndOnce() then
      return true
    end
    -- FIXME this makes `self:onEndOfBook()` get called twice if it does not
    -- return true in the first invocation...
    return self:onEndOfBook()
  end
  -- Back goes up one level, to the chapter list, as everywhere else in
  -- rakuyomi. KOReader's own Back still steps back through links followed
  -- inside the chapter first, and otherwise would offer to exit KOReader.
  eventListener.onBack = function()
    if not self.is_showing or not self.on_return_callback then
      return
    end
    local link = ui.link
    if link and ((link.isPageLinkSelected and link:isPageLinkSelected())
        or (link.location_stack and #link.location_stack > 0)) then
      return
    end
    self:onReturn()
    return true
  end
  -- The bar is laid out for the screen size: lay it out again on rotation.
  eventListener.onSetDimensions = function()
    transition_bar.layout()
  end
  eventListener.onSetRakuViewMode = function()
    self:setViewer(ui, ui.document.configurable.rakuyomi_view_mode)
  end

  table.insert(ui, 2, eventListener)

  -- GotoViewRel is handled locally by ReaderPaging via key_events/gestures and
  -- never broadcast through the widget tree, so a child event listener cannot
  -- catch it. Monkey-patch ReaderPaging directly instead.
  -- Guard against re-patching on every chapter switch.
  if ui.paging and not ui.paging._rakuyomi_patched then
    local orig_onGotoViewRel = ui.paging.onGotoViewRel
    ui.paging.onGotoViewRel = function(paging_self, diff, ...)
      if paging_self.view and paging_self.view.page_scroll then
        -- Continuous modes: keep the configured percentage of the visible
        -- content on screen after a page turn instead of jumping a full page.
        local view_height = paging_self.view.visible_area and paging_self.view.visible_area.h
        paging_self.overlap = PageOverlap.computePixels(
          view_height,
          G_reader_settings:readSetting('rakuyomi_page_overlap')
        )
      end
      if diff < 0 then
        local at_beginning
        if paging_self.view and paging_self.view.page_scroll then
          -- Scroll mode: only once the top of page 1 is on screen.
          at_beginning = self:scrolledToStart(paging_self.view)
        else
          -- Page mode: trigger on page 1, once a zoomed page has been
          -- panned back to its start (KOReader pans inside it first).
          at_beginning = paging_self.current_page == 1 and self:atStartOfPage(ui)
        end
        if at_beginning then
          -- The first time, bring the start-of-chapter bar up; the next
          -- time, open the previous chapter on its last page.
          local bar = self.transition_bar
          if bar and bar.showStartOnce() then
            return true
          end
          if self:onBeginningOfBook() then
            return true
          end
        end
      end
      return orig_onGotoViewRel(paging_self, diff, ...)
    end

    -- Dragging in the continuous modes (webtoons) moves the view with
    -- onScrollPanRel, which never reaches the ends of the chapter. When a
    -- drag goes nowhere because it is already at an end, bring that end's
    -- bar up. It only shows the bar: a drag is many small moves, and opening
    -- a chapter from one would be too easy to do by accident.
    local orig_onScrollPanRel = ui.paging.onScrollPanRel
    if orig_onScrollPanRel then
      ui.paging.onScrollPanRel = function(paging_self, diff, ...)
        local view = paging_self.view
        -- KOReader builds the page list again even when a drag cannot move,
        -- so compare where the view is rather than the list itself.
        local was_at_end = view and self:scrolledToEnd(ui, view)
        local was_at_start = view and self:scrolledToStart(view)
        local ret = orig_onScrollPanRel(paging_self, diff, ...)
        local bar = self.transition_bar
        if bar and view and diff and diff ~= 0 then
          if diff > 0 and was_at_end and self:scrolledToEnd(ui, view) then
            bar.showEndOnce()
          elseif diff < 0 and was_at_start and self:scrolledToStart(view) then
            bar.showStartOnce()
          end
        end
        return ret
      end
    end
    ui.paging._rakuyomi_patched = true
  end

  -- Going back from the next chapter: start on this one's last page.
  if self.open_at_end and ui.paging then
    self.open_at_end = false
    UIManager:nextTick(function()
      if ui.document and ui.paging then
        ui.paging:onGotoPage(ui.document:getPageCount())
      end
    end)
  end
  self:addRakuOptionsToReader(ui)
end

--- Used to add the "Go back to Rakuyomi" menu item. Is called from `ReaderUI`, via the
--- `registerToMainMenu` call done in `initializeFromReaderUI`.
--- @private
function MangaReader:addToMainMenu(menu_items)
  menu_items.go_back_to_rakuyomi = {
    text = _("Back to chapter list"),
    sorting_hint = "main",
    callback = function()
      self:onReturn()
    end
  }
end

--- Switches the reading direction (view mode) now and keeps it for this manga.
--- @param ui unknown the ReaderUI
--- @param viewer MangaViewer
function MangaReader:setViewer(ui, viewer)
  self.viewer = viewer
  self:applyViewMode(ui)
  if self.on_rtl_changed then
    self.on_rtl_changed(self.viewer)
  end
  local chapter = self.chapter
  if chapter then
    Trapper:wrap(function()
      Backend.setViewer(chapter.source_id, chapter.manga_id, viewer)
    end)
  end
end

--- Asks for the reading direction and switches to it.
--- @param ui unknown the ReaderUI
function MangaReader:chooseViewer(ui)
  require("ReadingDirectionDialog").show(self.viewer, function(viewer)
    self:setViewer(ui, viewer)
  end)
end

--- In continuous mode: whether the top of the first page is on screen.
--- @private
function MangaReader:scrolledToStart(view)
  return ScrollEnds.atStart(view.page_states)
end

--- In continuous mode: whether the bottom of the last page is on screen.
--- @private
function MangaReader:scrolledToEnd(ui, view)
  return ScrollEnds.atEnd(view.page_states, ui.document and ui.document:getPageCount())
end

--- Whether a page-mode view shows the start of its page: KOReader turns to
--- the previous page only from there, panning inside a zoomed page before.
--- @private
function MangaReader:atStartOfPage(ui)
  local view = ui.view
  local visible, page = view and view.visible_area, view and view.page_area
  if not (visible and page) then
    return true
  end
  local configurable = ui.document and ui.document.configurable
  local right_to_left = configurable and configurable.writing_direction and configurable.writing_direction > 0
  local bottom_to_top = ui.zooming and ui.zooming.zoom_bottom_to_top
  local slack = 1
  local x_ok, y_ok
  if right_to_left then
    x_ok = visible.x + visible.w >= page.x + page.w - slack
  else
    x_ok = visible.x <= page.x + slack
  end
  if bottom_to_top then
    y_ok = visible.y + visible.h >= page.y + page.h - slack
  else
    y_ok = visible.y <= page.y + slack
  end
  return x_ok and y_ok
end

--- Opens the previous chapter, or says there is none.
--- @param open_at_end boolean open it on its last page
--- @private
function MangaReader:openPreviousChapter(open_at_end)
  if not (self.is_showing and self.on_beginning_of_book_callback) then
    return
  end
  if not self.on_beginning_of_book_callback(open_at_end) then
    UIManager:show(InfoMessage:new { text = _("This is the first chapter") })
  end
end

--- @private
function MangaReader:onReturn()
  self:closeReaderUi(function()
    self.on_return_callback()
  end)
end

--- Leaves the reader for rakuyomi's home, on the page of the manga being read.
--- @private
function MangaReader:onHome()
  local chapter = self.chapter
  local on_home = self.on_home_callback
  self:closeReaderUi(function()
    if on_home then
      on_home()
      return
    end
    require("MangaHome").open(chapter and {
      focus_manga_id = chapter.manga_id,
      focus_manga_source_id = chapter.source_id,
    } or nil)
  end)
end

--- Opens the chapter list over the reader; picking a chapter opens it.
--- @private
function MangaReader:showChapterList()
  -- Not shown here: the list shows itself when created.
  require("ChapterListPopup"):create {
    chapter = self.chapter,
    chapters = self.chapters,
    on_chapter_selected = self.on_open_chapter,
  }
end

function MangaReader:closeReaderUi(done_callback)
  -- Let all event handlers run before closing the ReaderUI, because
  -- some stuff might break if we just remove it ASAP
  UIManager:nextTick(function()
    local FileManager = require("apps/filemanager/filemanager")

    -- we **have** to reopen the `FileManager`, because
    -- apparently this is the only way to get out of the `ReaderUI` without shit
    -- completely breaking (koreader really does not like when there's no `ReaderUI`
    -- nor `FileManager`)
    if ReaderUI.instance ~= nil then
      ReaderUI.instance:onClose()
    end
    if FileManager.instance ~= nil then
      FileManager.instance:reinit()
    else
      FileManager:showFiles()
    end

    -- Show rakuyomi's screen one moment later, once other plugins have
    -- reacted to the book closing (SimpleUI puts its home screen back then):
    -- shown before them, it would end up underneath.
    UIManager:nextTick(function()
      (done_callback or function() end)()

      MangaReader:clean()
    end)
  end)
end

--- @private
function MangaReader:clean()
  self.on_return_callback = nil
  self.chapter = nil
  self.chapters = nil
  self.path = nil
  self.viewer = nil
  self.state_viewer = nil
  self.on_rtl_changed = nil
  self.on_open_chapter = nil
  self.on_end_of_book_callback = nil
  self.on_beginning_of_book_callback = nil
  self.on_close_book_callback = nil
  self.on_home_callback = nil
  self.next_chapter = nil
  self.previous_chapter = nil
  self.open_at_end = nil
  self.transition_bar = nil
end

--- Keeps the chapters opened by Rakuyomi out of KOReader's reading history when the
--- `rakuyomi_disable_read_history` setting is enabled. Reading progress is still saved
--- by Rakuyomi and in the chapter's sidecar file.
--- @private
function MangaReader:hookReadHistory()
  if ReadHistory._rakuyomi_history_hooked then
    return
  end
  ReadHistory._rakuyomi_history_hooked = true

  local function is_enabled()
    return self.is_showing and G_reader_settings:isTrue('rakuyomi_disable_read_history')
  end

  local orig_add_item = ReadHistory.addItem
  ReadHistory.addItem = function(history, file, ts, ...)
    -- `ReaderUI` adds the document it opens without `ts`; items imported from the
    -- legacy history folder come with one and are left alone.
    -- Compare resolved paths, the way `updateLastBookTime` below does. A raw string
    -- comparison misses whenever the document reaches us through a symlink or with a
    -- trailing-slash difference, and the setting would then silently not apply.
    if ts == nil and self.path ~= nil and file ~= nil and is_enabled()
        and (file == self.path
            or (realpath(file) or file) == (realpath(self.path) or self.path)) then
      return
    end
    return orig_add_item(history, file, ts, ...)
  end

  -- `ReaderUI:onClose` refreshes the time of the first history item, assuming it is the
  -- document being closed. For a chapter kept out of the history, that item is another
  -- book (or missing, when the history is empty), so leave it alone.
  local orig_update_last_book_time = ReadHistory.updateLastBookTime
  if orig_update_last_book_time ~= nil then
    ReadHistory.updateLastBookTime = function(history, ...)
      local ui = ReaderUI.instance
      if is_enabled() and ui ~= nil and ui.document ~= nil then
        local top = history.hist[1]
        if top == nil or top.file ~= (realpath(ui.document.file) or ui.document.file) then
          return
        end
      end
      return orig_update_last_book_time(history, ...)
    end
  end
end

--- To be called when the last page of the manga is read.
function MangaReader:onEndOfBook()
  if self.is_showing then
    logger.info("Got end of book")

    self.on_end_of_book_callback(false)
    return true
  end
end

--- To be called when the user navigates before the first page of the manga.
function MangaReader:onBeginningOfBook()
  if self.is_showing and self.on_beginning_of_book_callback ~= nil then
    logger.info("Got beginning of book")

    -- Paging back from the first page: the previous chapter, on its last page.
    return self.on_beginning_of_book_callback(true)
  end
end

--- @private
function MangaReader:onReaderUiCloseWidget()
  if self.is_switching_document then
    return
  end

  if self.on_close_book_callback ~= nil then
    self.on_close_book_callback(self.chapter)
  end

  self.is_showing = false
end

--- @private
function MangaReader:overrideBtnFileManager(menu)
  local old_callback = menu.menu_items.filemanager.callback

  if self.is_showing then
    menu.menu_items.filemanager.callback = function()
      local key = "allow_commaneer_filemanager"
      if G_reader_settings:nilOrFalse(key) then
        local confirm_dialog
        confirm_dialog = ConfirmBox:new {
          text = "どーも" .. "\n" .. _("Do you want Rakuyomi to commandeer this button when you open it?") .. "\n\n" .. _("This setting only affects when you open it with Rakuyomi."),
          dismissable = false,
          ok_text = _("Yes"),
          cancel_text = _("No"),
          ok_callback = function()
            UIManager:close(confirm_dialog)

            G_reader_settings:saveSetting(key, true)
            self:onReturn()
          end,
          cancel_callback = function()
            UIManager:close(confirm_dialog)

            old_callback()
          end
        }

        UIManager:show(confirm_dialog)
      else
        self:onReturn()
      end
    end
  end
end

--- Adds a custom RTL toggle option to the KoptOptions config panel for manga reading.
--- The option appears alongside the existing View Mode toggle in the pageview tab.
--- When enabled, it sets zoom_direction to RTL (Right to Left, Top to Bottom)
--- and enables inverse_reading_order for RTL page turning.
--- @private
function MangaReader:addRakuOptionsToReader(ui)
  if ui == nil or ui.config == nil then
    return
  end

  local config = ui.config

  -- Shallow-copy the options table to avoid mutating the shared KoptOptions module.
  local new_options = shallow_clone(config.options)
  new_options.prefix = config.options.prefix

  -- Find the pageview panel (contains page_scroll / View Mode) and insert our option at position 2.
  for __, panel in ipairs(new_options) do
    if panel.icon == "appbar.pageview" then
      -- Check if the option was already added (e.g. on document switch without closing reader).
      local already_added = false
      for __, opt in ipairs(panel.options) do
        if opt.name == "rakuyomi_view_mode" then
          already_added = true
          break
        end
      end

      if not already_added then
        -- Create a copy of the panel's options array to avoid mutating KoptOptions.
        local new_panel_options = shallow_clone(panel.options)
        table.insert(new_panel_options, 2, {
          name = "rakuyomi_view_mode",
          name_text = _("View Mode"),
          toggle = { _("Default"), _("RTL"), _("LTR"), _("Vertical"), _("Scroll") },
          values = { MangaViewer.DefaultViewer, MangaViewer.Rtl, MangaViewer.Ltr, MangaViewer.Vertical, MangaViewer.Scroll },
          default_value = self.viewer,
          event = "SetRakuViewMode",
          help_text = _([[Choose how pages are displayed and navigated.
Options: Default (follow source), RTL (right-to-left for Japanese manga), LTR (left-to-right for Western comics), Vertical (long-strip webtoons), and Scroll (continuous scroll).]]),
          name_text_hold_callback = function()
            local dialog

            local ButtonDialog = require("widgets/MangaMenu")
            local current = G_reader_settings:readSetting('rakuyomi_global_viewer')

            local buttons = {
              { {
                text = _("Off") .. ((current == nil or current == '') and " *" or ""),
                callback = function()
                  UIManager:close(dialog)
                  G_reader_settings:saveSetting('rakuyomi_global_viewer', '')
                  self.viewer = MangaViewer[self.viewer] or MangaViewer.DefaultViewer
                  self:applyViewMode(ui)
                  self.on_rtl_changed(self.viewer)
                end
              } },
            }
            local viewer_options = {
              { name = "DefaultViewer", label = _("Default") },
              { name = "Rtl",           label = _("RTL") },
              { name = "Ltr",           label = _("LTR") },
              { name = "Vertical",      label = _("Vertical") },
              { name = "Scroll",        label = _("Scroll") },
            }
            for __, opt in ipairs(viewer_options) do
              local suffix = current == opt.name and " *" or ""
              table.insert(buttons, { {
                text = opt.label .. suffix,
                callback = function()
                  UIManager:close(dialog)
                  G_reader_settings:saveSetting('rakuyomi_global_viewer', opt.name)
                  self.viewer = MangaViewer[opt.name]
                  self:applyViewMode(ui)
                  self.on_rtl_changed(self.viewer)
                end
              } })
            end
            dialog = ButtonDialog:new {
              title = _("Global Viewer Override"),
              buttons = buttons,
            }
            UIManager:show(dialog)
          end,
        })
        panel.options = new_panel_options
      end
      break
    end
  end

  config.options = new_options

  local global_viewer_val = G_reader_settings:readSetting('rakuyomi_global_viewer')
  local has_global_override = global_viewer_val ~= nil and MangaViewer[global_viewer_val] ~= nil
  if has_global_override or self.state_viewer or G_reader_settings:nilOrTrue('rakuyomi_auto_viewer_mode') then
    self:applyViewMode(ui)
  else
    ui.document.configurable.rakuyomi_view_mode = 0
  end

  self:patchPressAsDefaultAndAddBtnNext(ui)
end

function MangaReader:applyViewMode(ui)
  -- Set default value on the document configurable.
  -- loadDefaults was already called during ReaderConfig:init() before we added
  -- this option, so we must set it manually.
  local doc = ui.document
  doc.configurable.rakuyomi_view_mode = self.viewer

  local kopt_mode = doc.configurable.page_scroll ~= nil

  if self.viewer == MangaViewer.Rtl or self.viewer == MangaViewer.Ltr then
    doc.configurable._modified = true
    if kopt_mode then
      if doc.configurable.page_scroll ~= 0 then
        ui:handleEvent(Event:new("ConfigChange", "page_scroll", 0))
        ui:handleEvent(Event:new("SetScrollMode", false))
      end
    else
      if doc.configurable.view_mode ~= 0 then
        ui:handleEvent(Event:new("ConfigChange", "view_mode", 0))
        ui:handleEvent(Event:new("SetViewMode", "page"))
      end
    end

    -- reset gap
    if doc.configurable._page_gap_height_changed then
      local gap = G_reader_settings:readSetting('kopt_page_gap_height') or 8
      ui:handleEvent(Event:new("ConfigChange", "page_gap_height", gap))
      ui:handleEvent(Event:new("PageGapUpdate", gap))

      doc.configurable._page_gap_height_changed = false
    end

    local rtl = (not G_reader_settings:isTrue('rakuyomi_never_rtl')) and self.viewer == MangaViewer.Rtl
    if ui.view.inverse_reading_order ~= rtl then
      ui.view:onToggleReadingOrder(rtl)
    end
  elseif self.viewer == MangaViewer.Scroll or self.viewer == MangaViewer.Vertical then
    doc.configurable._modified = true
    if kopt_mode then
      if doc.configurable.page_scroll ~= 1 then
        ui:handleEvent(Event:new("ConfigChange", "page_scroll", 1))
        ui:handleEvent(Event:new("SetScrollMode", true))
      end
    else
      if doc.configurable.view_mode ~= 1 then
        ui:handleEvent(Event:new("ConfigChange", "view_mode", 1))
        ui:handleEvent(Event:new("SetViewMode", "scroll"))
      end
    end

    if self.viewer == MangaViewer.Scroll then
      ui:handleEvent(Event:new("ConfigChange", "page_gap_height", 0))
      ui:handleEvent(Event:new("PageGapUpdate", 0))

      doc.configurable._page_gap_height_changed = true
    elseif doc.configurable._page_gap_height_changed then
      local gap = G_reader_settings:readSetting('kopt_page_gap_height') or 8
      ui:handleEvent(Event:new("ConfigChange", "page_gap_height", gap))
      ui:handleEvent(Event:new("PageGapUpdate", gap))
    end

    if ui.view.inverse_reading_order then
      ui.view:onToggleReadingOrder(false)
    end
  elseif self.viewer == MangaViewer.DefaultViewer then
    if doc.configurable._modified then
      doc.configurable:loadDefaults(ui.config.options)
      doc.configurable.rakuyomi_view_mode = 0
    end
  end

  if self.viewer ~= MangaViewer.DefaultViewer then
    -- The recommended reader settings are opt-in: each one is only enforced
    -- when its checkbox is enabled. Otherwise the reader settings configured by
    -- the user (including the defaults set from KOReader's own menus) are left
    -- untouched, so choices like "page crop: none" survive a chapter change.
    if G_reader_settings:isTrue('rakuyomi_page_margin') and doc.configurable.page_margin ~= nil and doc.configurable.page_margin > 0 then
      -- -- recommend option
      ui:handleEvent(Event:new("ConfigChange", "page_margin", 0))
      ui:handleEvent(Event:new("MarginUpdate", 0))
    end
    if G_reader_settings:isTrue('rakuyomi_trim_page') and doc.configurable.trim_page ~= 1 then
      ui:handleEvent(Event:new("ConfigChange", "trim_page", 1))
      ui:handleEvent(Event:new("PageCrop", "auto"))
    end
    if G_reader_settings:isTrue('rakuyomi_zoom_mode_type') and doc.configurable.zoom_mode_type ~= 2 then
      ui:handleEvent(Event:new("ConfigChange", "zoom_mode_type", 2))
      ui:handleEvent(Event:new("DefineZoom", "full"))
    end
    if G_reader_settings:isTrue('rakuyomi_zoom_mode_genus') and doc.configurable.zoom_mode_genus ~= 3 then
      ui:handleEvent(Event:new("ConfigChange", "zoom_mode_genus", 3))
      ui:handleEvent(Event:new("DefineZoom", "content"))
    end
  end

  self:reorderChapterButtons(ui)
end

--- When the settings menu is open with the previous/next chapter buttons and
--- the reading direction has just changed, reopens it so the buttons swap sides.
--- @private
function MangaReader:reorderChapterButtons(ui)
  local config = ui.config
  if not (config and config.config_dialog) or config._rakuyomi_buttons_rtl == nil then
    return
  end
  if config._rakuyomi_buttons_rtl == ui.view.inverse_reading_order then
    return
  end
  UIManager:nextTick(function()
    if config.config_dialog then
      config:onCloseConfigMenu()
      config:onShowConfigMenu()
    end
  end)
end

--patch frontend/apps/reader/modules/readerconfig.lua
function MangaReader:patchPressAsDefaultAndAddBtnNext(ui)
  local manga_reader = self
  local ConfigDialog = require("ui/widget/configdialog")
  local T = require("ffi/util").template

  function ui.config:onShowConfigMenu() -- luacheck: ignore self
    --- @patch code
    local options = shallow_clone(self.options)
    options.prefix = self.options.prefix

    local show_toolbar_extend = G_reader_settings:readSetting('rakuyomi_reader_extend') or 'bottom'

    local show_btn_prev = show_toolbar_extend == 'off' and G_reader_settings:nilOrTrue('rakuyomi_hide_btn_prev')
    local show_btn_next = show_toolbar_extend == 'off' and G_reader_settings:nilOrTrue('rakuyomi_show_btn_next')
    -- PREV goes first and NEXT last; when pages turn right to left (manga)
    -- they swap, so NEXT sits on the side the forward page-turn taps are.
    -- (The menu's tabs are mirrored by KOReader itself in right-to-left UI
    -- languages, as its tap zones are, so only the reading order matters.)
    local rtl = self.ui.view.inverse_reading_order
    local first_btn, last_btn
    if show_btn_prev then
      if rtl then last_btn = "btn_prev" else first_btn = "btn_prev" end
    end
    if show_btn_next then
      if rtl then first_btn = "btn_next" else last_btn = "btn_next" end
    end
    -- A button first moves every settings panel one place along: keep the
    -- menu opening on the panel it was on when that changes.
    local has_first = first_btn ~= nil
    if self._rakuyomi_has_first ~= nil and self._rakuyomi_has_first ~= has_first and self.last_panel_index then
      self.last_panel_index = self.last_panel_index + (has_first and 1 or -1)
    end
    self._rakuyomi_has_first = has_first
    -- Remembered so the menu can be rebuilt if the direction changes while
    -- it is open (see reorderChapterButtons).
    self._rakuyomi_buttons_rtl = nil
    if first_btn or last_btn then
      self._rakuyomi_buttons_rtl = rtl and true or false
    end
    -- Arrows (not the "first/last page" icons): each points to its own side.
    if first_btn then
      table.insert(options, 1, { icon = "chevron.left", name = first_btn, options = {} })
    end
    if last_btn then
      table.insert(options, { icon = "chevron.right", name = last_btn, options = {} })
    end
    -- Open on a settings panel, never on one of these buttons.
    if first_btn and self.last_panel_index == 1 then
      self.last_panel_index = 2
    elseif last_btn and self.last_panel_index == #options then
      self.last_panel_index = #options - 1
    end
    --- @/patch code

    --- @original
    self.config_dialog = ConfigDialog:new {
      document = self.document,
      ui = self.ui,
      configurable = self.configurable,
      config_options = options, --- @patch
      is_always_active = true,
      covers_footer = true,
      close_callback = function() self:onCloseCallback() end,
    }
    if self.ui.keyselection then self.ui.keyselection:stopHighlightIndicator(true) end -- stop any text selection in progress, if applicable
    self.ui:handleEvent(Event:new("DisableHinting"))
    --- @/original

    --- @patch code
    --- @description override onShowConfigPanel for listen chevron.right
    if show_btn_prev or show_btn_next then
      local onShowConfigPanel = self.config_dialog.onShowConfigPanel
      function self.config_dialog:onShowConfigPanel(index) -- luacheck: ignore self
        local name = self.config_options[index].name
        if name == "btn_next" then
          local bar = manga_reader.transition_bar
          manga_reader.on_end_of_book_callback(not (bar ~= nil and bar.lastPageShown()))
          return
        elseif name == "btn_prev" then
          manga_reader:openPreviousChapter(false)
          return
        end

        return onShowConfigPanel(self, index)
      end
    end
    --- @/patch code

    --- @patch code
    --- @description override press to make as default for rakuyomi_view_mode
    local onMakeDefault = self.config_dialog.onMakeDefault
    function self.config_dialog:onMakeDefault(name, name_text, values, labels, position, ...) -- luacheck: ignore self
      if name == "rakuyomi_view_mode" then
        UIManager:show(ConfirmBox:new {
          text = T(
            _("Set default %1 to %2?"),
            (name_text or ""),
            labels[position]
          ),
          ok_text = T(_("Set as default")),
          ok_callback = function()
            G_reader_settings:saveSetting('rakuyomi_global_viewer', Backend.MangaViewerName[values[position]] or '')

            self:update()
            UIManager:setDirty(self, function()
              return "ui", self.dialog_frame.dimen
            end)
          end,
        })
        return true
      end
      return onMakeDefault(self, name, name_text, values, labels, position, ...)
    end

    --- @/patch

    --- @patch
    if show_toolbar_extend ~= 'off' then
      local MangaReaderExtend = require("MangaReaderExtend")
      local update = self.config_dialog.update
      function self.config_dialog:update(...) -- luacheck: ignore self
        update(self, ...)

        if self.menu_extend then
          self.menu_extend:clear()
          self.menu_extend:init()
        else
          self.menu_extend = MangaReaderExtend:create {
            chapter = manga_reader.chapter,
            position = show_toolbar_extend == 'top' and 'top' or 'bottom',
            on_home_callback = function()
              -- Close this settings menu, then leave for rakuyomi's home.
              self.ui:handleEvent(Event:new("CloseConfigMenu"))
              manga_reader:onHome()
            end,
            -- The reading direction, shown and changed right in the bar.
            viewer_label = function()
              return require("ReadingDirectionDialog").shortLabel(manga_reader.viewer)
            end,
            on_direction_callback = function()
              -- Close this menu first: it is laid out for the old direction.
              self.ui:handleEvent(Event:new("CloseConfigMenu"))
              manga_reader:chooseViewer(self.ui)
            end,
            on_prev_callback = function()
              manga_reader:openPreviousChapter(false)
            end,
            on_next_callback = function()
              -- Read to the end? Then NEXT finishes this chapter, as paging
              -- past the last page does, and marks it read.
              local bar = manga_reader.transition_bar
              local finished = bar ~= nil and bar.lastPageShown()
              manga_reader.on_end_of_book_callback(not finished)
            end,
            -- Pages turn right to left: NEXT and PREV swap sides.
            is_rtl = function()
              return self.ui.view.inverse_reading_order
            end,
            on_chapter_name_callback = function()
              manga_reader:showChapterList()
            end,
          }
        end

        if show_toolbar_extend == 'top' then
          table.insert(self.dialog_frame[1], 1, self.menu_extend)
        else
          table.insert(self.dialog_frame[1], self.menu_extend)
        end
      end
    end

    --- @/patch

    --- @original
    -- show last used panel when opening config dialog
    self.config_dialog:onShowConfigPanel(self.last_panel_index)
    UIManager:show(self.config_dialog)
    self.ui:handleEvent(Event:new("HandledAsSwipe")) -- cancel any pan scroll made
    --- @/original
    return true
  end
end

MangaReader:hookReadHistory()

return MangaReader
