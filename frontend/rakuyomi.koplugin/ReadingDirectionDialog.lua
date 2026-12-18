local UIManager = require("ui/uimanager")
local _ = require("gettext+")

local Icons = require("Icons")
local InfoMessage = require("widgets/MangaNotice")
local MangaMenu = require("widgets/MangaMenu")

--- Lets the reader pick how a manga's pages go: right to left (manga), left
--- to right (comics), a vertical strip (webtoons) or continuous scroll. The
--- choice is kept for that manga. A manga never set follows its source, and
--- shows as AUTO; there is no choice to go back to that, as the reader
--- cannot know the source's suggestion until the manga is loaded again.
local ReadingDirectionDialog = {}

--- The choices, in the order shown.
--- @return { viewer: MangaViewer, label: string, short: string }[]
function ReadingDirectionDialog.choices()
  return {
    { viewer = MangaViewer.Rtl,           label = _("Right to left (manga)"),  short = _("RTL") },
    { viewer = MangaViewer.Ltr,           label = _("Left to right (comics)"), short = _("LTR") },
    { viewer = MangaViewer.Vertical,      label = _("Vertical (webtoon)"),     short = _("VERTICAL") },
    { viewer = MangaViewer.Scroll,        label = _("Continuous scroll"),      short = _("SCROLL") },
  }
end

--- A short name for `viewer`, for a button: RTL, LTR, VERTICAL, SCROLL, or
--- AUTO when the manga follows its source.
--- @param viewer MangaViewer|nil
--- @return string
function ReadingDirectionDialog.shortLabel(viewer)
  for __, choice in ipairs(ReadingDirectionDialog.choices()) do
    if choice.viewer == viewer then
      return choice.short
    end
  end
  return _("AUTO")
end

--- Says why a choice may not show as picked: the settings that win over a
--- per-manga choice.
--- @param viewer MangaViewer
local function explainOverrides(viewer)
  local global = G_reader_settings:readSetting("rakuyomi_global_viewer")
  if global ~= nil and global ~= "" and MangaViewer[global] ~= nil and MangaViewer[global] ~= viewer then
    UIManager:show(InfoMessage:new {
      text = _("Saved for this manga, but the global viewer override in Settings is on, so other chapters will open with it. Turn it off to choose per manga."),
    })
  elseif viewer == MangaViewer.Rtl and G_reader_settings:isTrue("rakuyomi_never_rtl") then
    UIManager:show(InfoMessage:new {
      text = _("Saved, but \"Never turn on RTL\" is on in Settings, so pages still turn left to right. Turn it off to read right to left."),
    })
  end
end

--- Shows the choices, the current one ticked.
--- @param current MangaViewer|nil
--- @param on_pick fun(viewer: MangaViewer)
function ReadingDirectionDialog.show(current, on_pick)
  local dialog
  local buttons = {}
  for __, choice in ipairs(ReadingDirectionDialog.choices()) do
    local ticked = choice.viewer == current
    table.insert(buttons, { {
      text = (ticked and (Icons.FA_CHECK .. "  ") or "") .. choice.label,
      callback = function()
        UIManager:close(dialog)
        on_pick(choice.viewer)
        explainOverrides(choice.viewer)
      end,
    } })
  end
  dialog = MangaMenu:new {
    title = _("Reading direction"),
    buttons = buttons,
  }
  UIManager:show(dialog)
end

return ReadingDirectionDialog
