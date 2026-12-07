local ButtonDialog = require("widgets/MangaMenu")
local DataStorage = require("datastorage")
local InfoMessage = require("widgets/MangaNotice")
local UIManager = require("ui/uimanager")
local lfs = require("libs/libkoreader-lfs")
local util = require("util")
local _ = require("gettext+")

--- What the Kindle shows while asleep: KOReader's own sleep screen, a
--- random image from your folder, or the cover of the manga you are reading.
---
--- It works through KOReader's own sleep screen settings. Before changing
--- them it keeps a copy of yours, and "KOReader default" puts that copy back.
local SleepScreen = {}

local MODE_KEY = "rakuyomi_sleep_screen" -- "default" | "images" | "manga"
local FOLDER_KEY = "rakuyomi_sleep_dir"
local SAVED_KEY = "rakuyomi_sleep_saved_koreader_settings"
local COVER_KEY = "rakuyomi_sleep_cover"

-- KOReader's sleep screen settings this changes, and puts back.
local KOREADER_SETTINGS = {
  "screensaver_type",
  "screensaver_dir",
  "screensaver_document_cover",
  "screensaver_show_message",
  "screensaver_message",
  "screensaver_message_vertical_position",
}


function SleepScreen.mode()
  return G_reader_settings:readSetting(MODE_KEY, "default")
end

function SleepScreen.imagesFolder()
  return G_reader_settings:readSetting(FOLDER_KEY) or (DataStorage:getDataDir() .. "/rakuyomi/sleep")
end

--- Turns a "file://" cover address into a path, or nil.
local function coverPath(manga)
  local cover = manga and manga.manga_cover
  if type(cover) ~= "string" or not cover:match("^file://") then
    return nil
  end
  local path = cover:gsub("^file://", ""):gsub("%%(%x%x)", function(hex)
    return string.char(tonumber(hex, 16))
  end)
  return path
end

--- Keeps a copy of your KOReader sleep screen settings, once.
local function keepKOReaderSettings()
  if G_reader_settings:has(SAVED_KEY) then
    return
  end
  local saved = {}
  for __, key in ipairs(KOREADER_SETTINGS) do
    -- Wrapped in a table so "not set" is kept too.
    saved[key] = { value = G_reader_settings:readSetting(key) }
  end
  G_reader_settings:saveSetting(SAVED_KEY, saved)
end

local function restoreKOReaderSettings()
  local saved = G_reader_settings:readSetting(SAVED_KEY)
  if not saved then
    return
  end
  for __, key in ipairs(KOREADER_SETTINGS) do
    local entry = saved[key]
    if entry and entry.value ~= nil then
      G_reader_settings:saveSetting(key, entry.value)
    else
      G_reader_settings:delSetting(key)
    end
  end
  G_reader_settings:delSetting(SAVED_KEY)
end

--- On a Kindle, Amazon's own lock screens (the ad one, and the plain one
--- with drawings) are drawn on top of KOReader's sleep screen. While a
--- rakuyomi mode is on, both are switched off; "KOReader default" brings
--- the plain one back. This only changes what Amazon's lock-screen program
--- (blanket) has loaded: restarting the Kindle undoes it.
local amazon_lock_screens_off = nil

local function setAmazonLockScreens(off)
  local Device = require("device")
  if not Device:isKindle() or amazon_lock_screens_off == off then
    return
  end
  amazon_lock_screens_off = off
  if off then
    os.execute("lipc-set-prop com.lab126.blanket unload ad_screensaver >/dev/null 2>&1;"
      .. " lipc-set-prop com.lab126.blanket unload screensaver >/dev/null 2>&1")
  else
    os.execute("lipc-set-prop com.lab126.blanket load screensaver >/dev/null 2>&1")
  end
  require("logger").info("rakuyomi: Amazon lock screens", off and "off" or "plain one on")
end

--- Points KOReader's sleep screen at what the chosen mode needs. Called
--- when the mode changes and whenever a chapter opens in the reader, so
--- "Manga I'm reading" follows what you read, not what you browse.
--- @param manga Manga|nil the manga being read, if any
function SleepScreen.apply(manga)
  local mode = SleepScreen.mode()
  if mode ~= "default" then
    setAmazonLockScreens(true)
  end
  if mode == "images" then
    local folder = SleepScreen.imagesFolder()
    util.makePath(folder)
    G_reader_settings:saveSetting("screensaver_type", "random_image")
    G_reader_settings:saveSetting("screensaver_dir", folder)
  elseif mode == "manga" then
    local cover = coverPath(manga)
    if cover then
      G_reader_settings:saveSetting(COVER_KEY, cover)
    end
    local saved_cover = G_reader_settings:readSetting(COVER_KEY)
    if saved_cover and lfs.attributes(saved_cover, "mode") ~= "file" then
      -- The cover was cleaned up from rakuyomi's cache: KOReader would fall
      -- back to its own logo. Keep the sleep screen as it is until a manga
      -- with a cover is read.
      saved_cover = nil
    end
    if saved_cover then
      G_reader_settings:saveSetting("screensaver_type", "document_cover")
      G_reader_settings:saveSetting("screensaver_document_cover", saved_cover)
      -- The cover alone: KOReader can only show text over it in a boxed
      -- message with an info icon, which covers the art.
      G_reader_settings:makeFalse("screensaver_show_message")
    end
  end
end

--- @param mode "default"|"images"|"manga"
--- @param manga Manga|nil
function SleepScreen.setMode(mode, manga)
  if mode == "default" then
    setAmazonLockScreens(false)
    restoreKOReaderSettings()
    G_reader_settings:saveSetting(MODE_KEY, "default")
    return
  end
  keepKOReaderSettings()
  G_reader_settings:saveSetting(MODE_KEY, mode)
  SleepScreen.apply(manga)
end

local function chooseFolder(on_done)
  local PathChooser = require("ui/widget/pathchooser")
  local folder = SleepScreen.imagesFolder()
  util.makePath(folder)
  UIManager:show(PathChooser:new {
    select_directory = true,
    select_file = false,
    path = folder,
    onConfirm = function(path)
      G_reader_settings:saveSetting(FOLDER_KEY, path)
      if SleepScreen.mode() == "images" then
        SleepScreen.apply()
      end
      if on_done then on_done() end
    end,
  })
end

--- The manga read most recently in `mangas`, or nil.
local function mostRecentlyRead(mangas)
  local latest
  for __, manga in ipairs(mangas or {}) do
    if manga.last_read and (not latest or manga.last_read > latest.last_read) then
      latest = manga
    end
  end
  return latest
end

--- The "Sleep screen" menu.
--- @param mangas Manga[]|nil the library shown, to find the manga read most recently
function SleepScreen.openMenu(mangas)
  local last_manga = mostRecentlyRead(mangas)
  local mode = SleepScreen.mode()
  local function mark(id, text)
    return (mode == id and "\u{25CF} " or "\u{25CB} ") .. text
  end

  local dialog
  local function pick(id, message)
    return function()
      UIManager:close(dialog)
      SleepScreen.setMode(id, last_manga)
      if message then
        UIManager:show(InfoMessage:new { text = message })
      end
    end
  end

  dialog = ButtonDialog:new {
    title = _("Sleep screen"),
    buttons = {
      { { text = mark("default", _("KOReader default")), callback = pick("default", nil) } },
      { {
        text = mark("images", _("My images")),
        callback = pick("images", _("Put your images in:") .. "\n"
          .. SleepScreen.imagesFolder():gsub("^%./", "koreader/")
          .. "\n\n" .. _("One is picked at random each time the Kindle sleeps.")),
      } },
      { {
        text = mark("manga", _("Manga I'm reading")),
        callback = pick("manga", _("The cover of the manga you read last is shown.")),
      } },
      { {
        text = _("Choose images folder"),
        callback = function()
          UIManager:close(dialog)
          chooseFolder()
        end,
      } },
    },
  }
  UIManager:show(dialog)
end

return SleepScreen
