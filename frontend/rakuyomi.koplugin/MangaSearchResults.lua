local ButtonDialog = require("widgets/MangaMenu")
local UIManager = require("ui/uimanager")
local InfoMessage = require("widgets/MangaNotice")
local _ = require("gettext+")
local T = require("ffi/util").template
local addToPlaylist = require("handlers/addToPlaylist")
local setReadingStatus = require("handlers/setReadingStatus")
local NetworkMgr = require("ui/network/manager")

local Backend = require("Backend")
local ErrorDialog = require("ErrorDialog")
local MangaList = require("widgets/MangaList")
local Style = require("widgets/MangaStyle")
local LoadingDialog = require("LoadingDialog")
local ChapterListing = require("ChapterListing")
local Testing = require("testing")
local Icons = require("Icons")
local MangaInfoWidget = require("MangaInfoWidget")
local calcLastReadText = require("utils/calcLastReadText")
local timeAgo = require("utils/timeAgo")
local Trapper = require("ui/trapper")
local format_languages = require("utils/formatLanguages")

--- @class MangaSearchResults: { [any]: any }
--- @field results Manga[]
--- @field on_return_callback fun(): nil
local MangaSearchResults = MangaList:extend {
  name = "manga_search_results",
  is_enable_shortcut = false,
  is_popout = false,
  title = _("Search results..."),

  -- list of mangas
  results = nil,
  -- callback to be called when pressing the back button
  on_return_callback = nil,
  -- pagination
  search_text = nil,
  exclude = nil,
  result_page = 1,
  has_next_page = false,
}

function MangaSearchResults:init()
  local results = self.results or {}
  local page = self.page
  MangaList.init(self)
  self.page = page

  -- see `ChapterListing` for an explanation on this
  self.paths = { 0 }
  self.on_return_callback = nil
  self.results = results
  self:updateItems()
end

function MangaSearchResults:barLabel()
  if self.search_text and self.search_text ~= "" then
    return "\u{201C}" .. self.search_text .. "\u{201D}"
  end
  return _("Search results")
end

function MangaSearchResults:barButtons()
  return {
    Style.iconButton { icon = "appbar.search", on_tap = function() self:searchAgain() end },
  }
end

--- Asks for new search text and shows its results in place of these.
function MangaSearchResults:searchAgain()
  local InputDialog = require("ui/widget/inputdialog")
  local dialog
  dialog = InputDialog:new {
    title = _("Search manga"),
    input = self.search_text or "",
    buttons = { {
      {
        text = _("Cancel"),
        id = "close",
        callback = function() UIManager:close(dialog) end,
      },
      {
        text = _("Search"),
        is_enter_default = true,
        callback = function()
          local text = dialog:getInputText()
          UIManager:close(dialog)
          if not text or text:match("^%s*$") then
            return
          end
          local on_return = self.on_return_callback
          Trapper:wrap(function()
            if MangaSearchResults:searchAndShow(text, self.exclude, on_return) then
              UIManager:close(self)
            end
          end)
        end,
      },
    } },
  }
  UIManager:show(dialog)
  dialog:onShowKeyboard()
end

--- A row's right side: ADD, or IN LIBRARY to remove it again. Black marks
--- the state (in the library), not the action, so a page of results is not
--- a column of black blocks.
function MangaSearchResults:buildRow(item, inner_w)
  local manga = item.manga
  if not manga or manga.callback then
    return MangaList.buildRow(self, item, inner_w)
  end
  return MangaList.buildRow(self, item, inner_w, Style.textButton {
    text = manga.in_library and _("IN LIBRARY") or _("+ ADD"),
    width = Style.px(190),
    height = Style.px(72),
    size = 22,
    border = Style.px(4),
    dark = manga.in_library,
    on_tap = function() self:toggleLibrary(manga) end,
  })
end

function MangaSearchResults:onClose()
  UIManager:close(self)
  if self.on_return_callback then
    self.on_return_callback()
  end
end

--- Updates the menu item contents with the manga information
--- @private
function MangaSearchResults:updateItems()
  self.item_table = self:generateItemTableFromSearchResults(self.results)
  if #self.item_table == 0 then
    self.item_table = { {
      text = _("No manga found.") .. "\n" .. _("Try another spelling, or search more sources."),
      select_enabled = false,
    } }
  end
  MangaList.updateItems(self)
end

--- Generates the item table for displaying the search results.
--- @private
--- @param results Manga[]
--- @return table
function MangaSearchResults:generateItemTableFromSearchResults(results)
  local item_table = {}

  for __, manga in ipairs(results) do
    local mandatory_parts = {}
    if manga.last_read then
      table.insert(mandatory_parts, calcLastReadText(manga.last_read) .. " ")
    end

    if manga.unread_chapters_count ~= nil and manga.unread_chapters_count > 0 then
      table.insert(mandatory_parts, Icons.FA_BELL .. manga.unread_chapters_count)
    end

    if manga.in_library then
      table.insert(mandatory_parts, Icons.COD_LIBRARY)
    end

    local mandatory = table.concat(mandatory_parts)

    local source_text = manga.source.name
    local languages_text = format_languages(manga.source.languages)
    if languages_text then
      source_text = source_text .. " (" .. languages_text .. ")"
    end

    local sub_parts = { source_text }
    if manga.last_read then
      table.insert(sub_parts, T(_("read %1"), timeAgo(manga.last_read)))
    end
    if manga.unread_chapters_count ~= nil and manga.unread_chapters_count > 0 then
      table.insert(sub_parts, manga.unread_chapters_count .. " " .. _("unread"))
    end

    table.insert(item_table, {
      manga = manga,
      text = manga.title,
      post_text = source_text,
      mandatory = mandatory,
      title = manga.title,
      sub = table.concat(sub_parts, " \u{00B7} "),
      cover = manga.manga_cover,
      show_cover = true,
    })
  end

  if self.has_next_page then
    table.insert(item_table, {
      text = "(" .. _("Next page") .. " " .. (self.result_page + 1) .. ")",
      title = _("Load more results") .. " \u{203A}",
      manga = {
        callback = function()
          self:loadNextPage()
        end,
      },
      bold = true
    })
  end

  return item_table
end

--- @private
function MangaSearchResults:onReturn()
  table.remove(self.paths)

  self:onClose()
end

--- @param errors SearchError[]
local function formatSearchErrors(errors)
  if not errors or #errors == 0 then
    return _("No errors")
  end

  local max_items = 5
  local lines = {}

  for i = 1, math.min(#errors, max_items) do
    local err = errors[i]
    table.insert(lines, string.format(
      "%s | %s",
      err.source_id,
      err.reason
    ))
  end

  if #errors > max_items then
    table.insert(lines, string.format(_("… and %d more errors"), #errors - max_items))
  end

  return table.concat(lines, "\n")
end
--- Searches for mangas and shows the results.
--- @param search_text string The text to be searched for.
--- @param exclude string[]
--- @param onReturnCallback any
--- @return boolean
function MangaSearchResults:searchAndShow(search_text, exclude, onReturnCallback)
  local cancel_id = Backend.createCancelId()
  local response, cancelled = LoadingDialog:showAndRun(
    _("Searching for") .. " \"" .. search_text .. "\"",
    function() return Backend.searchMangas(cancel_id, search_text, exclude) end,
    function()
      Backend.cancel(cancel_id)
      local cancelledMessage = InfoMessage:new {
        text = _("Search cancelled."),
      }
      UIManager:show(cancelledMessage)
    end
  )

  if cancelled then
    return false
  end

  if response.type == 'ERROR' then
    ErrorDialog:show(response.message)

    return false
  end

  local results = response.body[1]
  local has_next_page = response.body[3] == true

  local ui = MangaSearchResults:new {
    results = results,
    search_text = search_text,
    exclude = exclude,
    result_page = 1,
    has_next_page = has_next_page,
    on_return_callback = onReturnCallback,
    covers_fullscreen = true, -- hint for UIManager:_repaint()
    page = self.page
  }
  ui.on_return_callback = onReturnCallback
  UIManager:show(ui)
  if #response.body[2] > 0 then
    UIManager:show(InfoMessage:new {
      text = formatSearchErrors(response.body[2])
    })
  end


  Testing:emitEvent("manga_search_results_shown")

  return true
end

--- Loads the next page of search results.
--- @private
function MangaSearchResults:loadNextPage()
  Trapper:wrap(function()
    local search_text = self.search_text
    if not search_text or search_text == "" then
      return
    end

    local cancel_id = Backend.createCancelId()
    local next_page = self.result_page + 1
    local response, cancelled = LoadingDialog:showAndRun(
      _("Searching for") .. " \"" .. search_text .. "\"",
      function() return Backend.searchMangas(cancel_id, search_text, self.exclude, next_page) end,
      function()
        Backend.cancel(cancel_id)

        local cancelledMessage = InfoMessage:new {
          text = _("Search cancelled."),
        }
        UIManager:show(cancelledMessage)
      end
    )

    if cancelled then
      return
    end

    if response.type == 'ERROR' then
      ErrorDialog:show(response.message)
      return
    end

    local results = response.body[1]
    self.has_next_page = response.body[3] == true

    for __, manga in ipairs(results) do
      table.insert(self.results, manga)
    end
    self.result_page = next_page
    self:updateItems()

    if #response.body[2] > 0 then
      UIManager:show(InfoMessage:new {
        text = formatSearchErrors(response.body[2])
      })
    end

    Testing:emitEvent("manga_search_results_shown")
  end)
end

--- @private
function MangaSearchResults:onPrimaryMenuChoice(item)
  if item.manga and item.manga.callback then
    item.manga.callback()
    return
  end

  Trapper:wrap(function()
    --- @type Manga
    local manga = item.manga

    local onReturnCallback = function()
      local ui = MangaSearchResults:new {
        results = self.results,
        search_text = self.search_text,
        exclude = self.exclude,
        result_page = self.result_page,
        has_next_page = self.has_next_page,
        on_return_callback = self.on_return_callback,
        covers_fullscreen = true, -- hint for UIManager:_repaint()
        page = self.page
      }
      ui.on_return_callback = self.on_return_callback
      UIManager:show(ui)
    end

    if ChapterListing:fetchAndShow(manga, onReturnCallback) then
      UIManager:close(self)
    end
  end)
end

--- Adds the manga to your library, or removes it if it is there.
--- @param manga Manga
function MangaSearchResults:toggleLibrary(manga)
  Trapper:wrap(function()
    --- @type ErrorResponse
    local err
    if manga.in_library then
      err = Backend.removeMangaFromLibrary(manga.source.id, manga.id)
    else
      err = Backend.addMangaToLibrary(manga.source.id, manga.id)
    end

    if err.type == 'ERROR' then
      ErrorDialog:show(err.message)

      return
    end

    local added = manga.in_library
    manga.in_library = not added
    -- Show the new state at once: the details refresh below can fail or be
    -- cancelled, and the row must not keep offering + ADD for a manga that
    -- is already in the library.
    self:updateItems()

    local settings = Backend.getSettings()
    local view_mode = settings.type == 'SUCCESS' and settings.body.library_view_mode or 'base'
    if manga.in_library and view_mode ~= 'base' then
      if NetworkMgr:isConnected() then
        local cancel_id = Backend.createCancelId()
        local response, cancelled = LoadingDialog:showAndRun(
          _("Refreshing details..."),
          function() return Backend.refreshMangaDetails(cancel_id, manga.source.id, manga.id) end,
          function()
            Backend.cancel(cancel_id)

            local cancelledMessage = InfoMessage:new {
              text = _("Refresh details cancelled."),
            }
            UIManager:show(cancelledMessage)
          end
        )

        if cancelled then
          return false
        end

        if response.type == 'ERROR' then
          ErrorDialog:show(response.message)

          return false
        end
      end
    end

    self:updateItems()

    Testing:emitEvent(added and "manga_removed_from_library" or "manga_added_to_library", {
      source_id = manga.source.id,
      manga_id = manga.id,
    })
  end)
end

--- @private
function MangaSearchResults:onContextMenuChoice(item)
  if item.manga and item.manga.callback then
    item.manga.callback()
    return
  end

  --- @type Manga
  local manga = item.manga

  local dialog
  local buttons = {
    {
      {
        text_func = function()
          if manga.in_library then
            return Icons.FA_BELL .. " " .. _("Remove from Library")
          end

          return Icons.FA_BELL .. " " .. _("Add to Library")
        end,
        callback = function()
          UIManager:close(dialog)
          self:toggleLibrary(manga)
        end
      },
    },
    {
      {
        text = Icons.FA_PLUS .. " " .. _("Add to Category"),
        callback = function()
          UIManager:close(dialog)
          addToPlaylist(manga)
        end
      }
    },
    {
      {
        text = _("Set reading status"),
        callback = function()
          UIManager:close(dialog)
          setReadingStatus(manga)
        end
      }
    },
    {
      {
        text = Icons.INFO .. " " .. _("Details"),
        callback = function()
          UIManager:close(dialog)

          Trapper:wrap(function()
            local onReturnCallback = function()
              local ui = MangaSearchResults:new {
                results = self.results,
                search_text = self.search_text,
                exclude = self.exclude,
                result_page = self.result_page,
                has_next_page = self.has_next_page,
                on_return_callback = self.on_return_callback,
                covers_fullscreen = true, -- hint for UIManager:_repaint()
                page = self.page
              }
              ui.on_return_callback = self.on_return_callback
              UIManager:show(ui)
            end
            if MangaInfoWidget:fetchAndShow(manga, onReturnCallback) then
              UIManager:close(self)
            end
          end)
        end
      }
    },
  }

  dialog = ButtonDialog:new {
    buttons = buttons,
  }

  UIManager:show(dialog)
end

return MangaSearchResults
