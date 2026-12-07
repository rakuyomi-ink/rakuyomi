local ButtonDialog = require("widgets/MangaMenu")
local DataStorage = require("datastorage")
local InputDialog = require("ui/widget/inputdialog")
local LuaSettings = require("luasettings")
local UIManager = require("ui/uimanager")
local _ = require("gettext+")

--- Your own rating (1 to 5 stars) and a short note for each manga.
---
--- Kept on the device in koreader/settings/rakuyomi_notes.lua, not in the
--- server's database, so they need no server change; they do not sync
--- between devices.
local MangaNotes = {}

local FILE = DataStorage:getSettingsDir() .. "/rakuyomi_notes.lua"
local MAX_STARS = 5

--- @type LuaSettings|nil
local store = nil

local function getStore()
  if not store then
    store = LuaSettings:open(FILE)
  end
  return store
end

--- @param manga Manga
local function keyOf(manga)
  return (manga.source and manga.source.id or "") .. "/" .. manga.id
end

--- @param manga Manga
--- @return { rating: number|nil, note: string|nil }
function MangaNotes.get(manga)
  return getStore():readSetting(keyOf(manga)) or {}
end

local function save(manga, entry)
  local key = keyOf(manga)
  if entry.rating == nil and (entry.note == nil or entry.note == "") then
    getStore():delSetting(key)
  else
    getStore():saveSetting(key, entry)
  end
  getStore():flush()
end

--- @param manga Manga
--- @param rating number|nil 1 to 5, or nil to clear
function MangaNotes.setRating(manga, rating)
  local entry = MangaNotes.get(manga)
  entry.rating = rating
  save(manga, entry)
end

--- @param manga Manga
--- @param note string|nil
function MangaNotes.setNote(manga, note)
  local entry = MangaNotes.get(manga)
  entry.note = (note and note:match("^%s*(.-)%s*$")) or nil
  if entry.note == "" then
    entry.note = nil
  end
  save(manga, entry)
end

--- "★★★★☆" for a rating of 4, or nil when there is no rating.
--- @param rating number|nil
function MangaNotes.stars(rating)
  if not rating then
    return nil
  end
  return string.rep("\u{2605}", rating) .. string.rep("\u{2606}", MAX_STARS - rating)
end

--- Asks for a rating from 1 to 5 stars.
--- @param manga Manga
--- @param on_done fun()|nil called after the rating changed
function MangaNotes.openRatingDialog(manga, on_done)
  local current = MangaNotes.get(manga).rating
  local dialog
  local buttons = {}
  for stars = MAX_STARS, 1, -1 do
    table.insert(buttons, { {
      text = MangaNotes.stars(stars) .. (stars == current and ("  " .. _("(current)")) or ""),
      callback = function()
        UIManager:close(dialog)
        MangaNotes.setRating(manga, stars)
        if on_done then on_done() end
      end,
    } })
  end
  table.insert(buttons, { {
    text = _("No rating"),
    enabled = current ~= nil,
    callback = function()
      UIManager:close(dialog)
      MangaNotes.setRating(manga, nil)
      if on_done then on_done() end
    end,
  } })
  dialog = ButtonDialog:new {
    title = _("Rate") .. " " .. (manga.title or ""),
    buttons = buttons,
  }
  UIManager:show(dialog)
end

--- Asks for a short note. An empty note removes it.
--- @param manga Manga
--- @param on_done fun()|nil called after the note changed
function MangaNotes.openNoteDialog(manga, on_done)
  local dialog
  dialog = InputDialog:new {
    title = _("Note for") .. " " .. (manga.title or ""),
    input = MangaNotes.get(manga).note or "",
    input_hint = _("For example: stopped at the tournament arc"),
    allow_newline = false,
    buttons = { {
      {
        text = _("Cancel"),
        id = "close",
        callback = function()
          UIManager:close(dialog)
        end,
      },
      {
        text = _("Save"),
        is_enter_default = true,
        callback = function()
          local text = dialog:getInputText()
          UIManager:close(dialog)
          MangaNotes.setNote(manga, text)
          if on_done then on_done() end
        end,
      },
    } },
  }
  UIManager:show(dialog)
  dialog:onShowKeyboard()
end

return MangaNotes
