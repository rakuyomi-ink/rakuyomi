local FrameContainer = require("ui/widget/container/framecontainer")
local Geom = require("ui/geometry")
local HorizontalGroup = require("ui/widget/horizontalgroup")
local HorizontalSpan = require("ui/widget/horizontalspan")
local VerticalGroup = require("ui/widget/verticalgroup")
local BD = require("ui/bidi")
local Device = require("device")
local Icons = require("Icons")
local _ = require("gettext+")
local getChapterDisplayName = require("utils/getChapterDisplayName")
local transitionLayout = require("chapters/transitionLayout")

local Style = require("widgets/MangaStyle")

local Screen = Device.screen
local px = Style.px

--- Rakuyomi's chapter bar, shown with KOReader's bottom (or top) settings
--- menu while reading a chapter:
---   [ HOME ] [ RTL ] [ ‹ PREV ] [  Chapter name  ] [ NEXT › ]
--- When pages turn right to left (manga), NEXT and PREV swap sides, so NEXT
--- sits on the side the forward page-turn taps are:
---   [ HOME ] [ RTL ] [ ‹ NEXT ] [  Chapter name  ] [ PREV › ]
--- The second button shows the reading direction and lets you change it.
--- HOME leaves the reader for rakuyomi's home; the chapter's name, marked
--- with a list icon, opens the chapter list. The row is laid out on physical
--- sides, as KOReader's tap zones are, also in right-to-left UI languages.
---
--- @class MangaReaderExtend
--- @field new any
--- @field chapter Chapter
--- @field position "top"|"bottom" Where to render the toolbar.
--- @field on_home_callback fun(): nil
--- @field on_prev_callback fun(): nil
--- @field on_next_callback fun(): nil
--- @field on_chapter_name_callback fun(): nil
--- @field on_direction_callback? fun(): nil
--- @field viewer_label? fun(): string
local MangaReaderExtend = FrameContainer:extend {
  bordersize = 0,
  padding = 0,
}

--- @class MangaReaderExtendOpenOptions OpenOptions
--- @field chapter Chapter
--- @field position "top"|"bottom"
--- @field on_home_callback fun(): nil
--- @field on_prev_callback fun(): nil
--- @field on_next_callback fun(): nil
--- @field on_chapter_name_callback fun(): nil
--- @field is_rtl fun(): boolean|nil whether pages currently turn right to left
--- @field viewer_label? fun(): string the reading direction, shortly: RTL, LTR...
--- @field on_direction_callback? fun(): nil opens the reading direction choice
--- @param opts MangaReaderExtendOpenOptions
function MangaReaderExtend:create(opts)
  return MangaReaderExtend:new {
    chapter = opts.chapter,
    position = opts.position,
    on_home_callback = opts.on_home_callback,
    on_prev_callback = opts.on_prev_callback,
    on_next_callback = opts.on_next_callback,
    on_chapter_name_callback = opts.on_chapter_name_callback,
    is_rtl = opts.is_rtl,
    viewer_label = opts.viewer_label,
    on_direction_callback = opts.on_direction_callback,
  }
end

local BUTTON_H = px(76)

function MangaReaderExtend:init()
  local width = Screen:getWidth()
  local inner_w = width - 2 * Style.MARGIN
  local gap = Style.GAP
  local home_w, prev_w, next_w = px(150), px(150), px(150)
  local dir_w = self.on_direction_callback and px(150) or 0
  local spans = self.on_direction_callback and 4 or 3
  local name_w = math.max(px(120), inner_w - home_w - dir_w - prev_w - next_w - spans * gap)

  local function button(text, w, on_tap, dark, border)
    return Style.textButton {
      text = text,
      width = w,
      height = BUTTON_H,
      size = 22,
      border = border or px(4),
      dark = dark,
      on_tap = on_tap,
    }
  end

  -- Checked each time the bar is built, so it follows the reading mode.
  local rtl = self.is_rtl and self.is_rtl() or false
  local left, right
  if transitionLayout.forwardOnLeft(rtl, BD.mirroredUILayout()) then
    left = button("\u{2039} " .. _("NEXT"), next_w, self.on_next_callback, true)
    right = button(_("PREV") .. " \u{203A}", prev_w, self.on_prev_callback)
  else
    left = button("\u{2039} " .. _("PREV"), prev_w, self.on_prev_callback)
    right = button(_("NEXT") .. " \u{203A}", next_w, self.on_next_callback, true)
  end

  local row = HorizontalGroup:new {
    align = "center",
    allow_mirroring = false,
    button(_("HOME"), home_w, self.on_home_callback),
    HorizontalSpan:new { width = gap },
  }
  if self.on_direction_callback then
    local label = self.viewer_label and self.viewer_label() or _("AUTO")
    table.insert(row, button(label, dir_w, self.on_direction_callback, false, px(2)))
    table.insert(row, HorizontalSpan:new { width = gap })
  end
  for __, widget in ipairs({
    left,
    HorizontalSpan:new { width = gap },
    button(Icons.FA_LIST .. "  " .. (self.chapter and getChapterDisplayName(self.chapter) or ""), name_w, self.on_chapter_name_callback, false, px(2)),
    HorizontalSpan:new { width = gap },
    right,
  }) do
    table.insert(row, widget)
  end

  local padded = FrameContainer:new {
    bordersize = 0,
    background = Style.PAPER,
    padding = 0,
    padding_top = px(14),
    padding_bottom = px(14),
    padding_left = Style.MARGIN,
    padding_right = Style.MARGIN,
    margin = 0,
    row,
  }
  local rule = Style.rule(width, Style.RULE)

  local content
  if self.position == "top" then
    content = VerticalGroup:new { padded, rule }
  else
    content = VerticalGroup:new { rule, padded }
  end
  local size = content:getSize()
  self.dimen = Geom:new { x = 0, y = 0, w = size.w, h = size.h }
  table.insert(self, content)
end

return MangaReaderExtend
