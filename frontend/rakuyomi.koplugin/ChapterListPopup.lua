local InputDialog = require("ui/widget/inputdialog")
local UIManager = require("ui/uimanager")
local _ = require("gettext+")

local InfoMessage = require("widgets/MangaNotice")
local MangaList = require("widgets/MangaList")
local Style = require("widgets/MangaStyle")

--- Filter chapters by query string matching against chapter title, volume/chapter numbers.
--- Returns a new filtered list (reference-safe, does not mutate input).
--- @param chapters Chapter[]
--- @param query string
--- @return Chapter[]
local function filterChapters(chapters, query)
  if query == "" then return chapters end
  local q = query:lower()
  local result = {}
  for __, ch in ipairs(chapters) do
    local text = ""
    if ch.volume_num then text = text .. ch.volume_num end
    if ch.chapter_num then text = text .. ch.chapter_num end
    if ch.title then text = text .. ch.title end
    if ch.scanlator then text = text .. ch.scanlator end
    if text:lower():find(q, 1, true) then
      table.insert(result, ch)
    end
  end
  return result
end

--- The chapter picker opened from the reader (tap the chapter's name in
--- rakuyomi's chapter bar): the manga's chapters as rows, the one being
--- read tagged READING, a search, and a pager. It opens on the page that
--- holds the chapter being read.
local ChapterListPopup = MangaList:extend {
  name = "chapter_list_popup",
  title = _("Chapters"),
  -- Chapter rows have no cover, so they are shorter than manga rows.
  row_height = Style.px(118),
}

--- @class ChapterListPopupOpenOptions
--- @field chapter Chapter
--- @field chapters Chapter[]
--- @field on_chapter_selected fun(chapter: Chapter): nil

--- Shows the picker.
--- @param opts ChapterListPopupOpenOptions
function ChapterListPopup:create(opts)
  return ChapterListPopup:new {
    chapter = opts.chapter,
    chapters = opts.chapters or {},
    on_chapter_selected = opts.on_chapter_selected,
  }
end

function ChapterListPopup:init()
  MangaList.init(self)
  self.search_query = ""
  self.display_chapters = self.chapters
  -- Open on the page holding the chapter being read.
  for i, chapter in ipairs(self.display_chapters) do
    if self.chapter and chapter.id == self.chapter.id then
      self.itemnumber = i
      break
    end
  end
  self:updateItems()
  UIManager:show(self)
end

function ChapterListPopup:barLabel()
  if self.search_query ~= "" then
    return "\u{201C}" .. self.search_query .. "\u{201D}"
  end
  return _("Chapters")
end

function ChapterListPopup:barButtons()
  return {
    Style.iconButton { icon = "appbar.search", on_tap = function() self:onSearch() end },
  }
end

function ChapterListPopup:updateItems()
  local ChapterListing = require("ChapterListing")
  local items = {}
  for __, chapter in ipairs(self.display_chapters) do
    local item = ChapterListing.renderChapterItem(chapter, false, true)
    item.chapter = chapter
    if self.chapter and chapter.id == self.chapter.id then
      item.tag = _("READING")
      item.tag_dark = true
      item.tag_soft = false
    end
    table.insert(items, item)
  end
  if #items == 0 then
    items = { {
      text = self.search_query ~= "" and _("No chapters match your search.") or _("No chapters."),
      select_enabled = false,
    } }
  end
  self.item_table = items
  MangaList.updateItems(self)
end

function ChapterListPopup:onPrimaryMenuChoice(item)
  local chapter = item.chapter
  if not chapter then
    return
  end
  if chapter.locked then
    UIManager:show(InfoMessage:new { text = _("Chapter is locked") })
    return
  end
  UIManager:close(self)
  if not self.chapter or chapter.id ~= self.chapter.id then
    self.on_chapter_selected(chapter)
  end
end

function ChapterListPopup:onSearch()
  local dialog
  dialog = InputDialog:new {
    title = _("Search chapters"),
    input = self.search_query,
    input_type = "text",
    buttons = {
      {
        { text = _("Cancel"), id = "close", callback = function() UIManager:close(dialog) end },
        {
          text = _("Search"),
          is_enter_default = true,
          callback = function()
            local query = dialog:getInputText() or ""
            UIManager:close(dialog)
            self.search_query = query:match("^%s*(.-)%s*$")
            self.display_chapters = filterChapters(self.chapters, self.search_query)
            self.page = 1
            self:updateItems()
          end,
        },
      },
    },
  }
  UIManager:show(dialog)
  dialog:onShowKeyboard()
end

--- The back arrow first clears a search, then closes the picker.
function ChapterListPopup:goBack()
  if self.search_query ~= "" then
    self.search_query = ""
    self.display_chapters = self.chapters
    self.page = 1
    self:updateItems()
    return
  end
  self:onClose()
end

return ChapterListPopup
