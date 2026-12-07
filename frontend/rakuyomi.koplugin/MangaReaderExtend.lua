local FrameContainer = require("ui/widget/container/framecontainer")
local Geom = require("ui/geometry")
local HorizontalGroup = require("ui/widget/horizontalgroup")
local HorizontalSpan = require("ui/widget/horizontalspan")
local VerticalGroup = require("ui/widget/verticalgroup")
local Device = require("device")
local _ = require("gettext+")
local getChapterDisplayName = require("utils/getChapterDisplayName")

local Style = require("widgets/MangaStyle")

local Screen = Device.screen
local px = Style.px

--- Rakuyomi's chapter bar, shown with KOReader's bottom (or top) settings
--- menu while reading a chapter:
---   [ CHAPTERS ] [ ‹ PREV ] [  Chapter name  ] [ NEXT › ]
--- When pages turn right to left (manga), NEXT and PREV swap sides, so NEXT
--- sits on the side the pages move towards:
---   [ CHAPTERS ] [ ‹ NEXT ] [  Chapter name  ] [ PREV › ]
--- CHAPTERS leaves the chapter for the chapter list; tapping the name
--- opens the chapter picker.
---
--- @class MangaReaderExtend
--- @field new any
--- @field chapter Chapter
--- @field position "top"|"bottom" Where to render the toolbar.
--- @field on_chapters_callback fun(): nil
--- @field on_prev_callback fun(): nil
--- @field on_next_callback fun(): nil
--- @field on_chapter_name_callback fun(): nil
local MangaReaderExtend = FrameContainer:extend {
  bordersize = 0,
  padding = 0,
}

--- @class MangaReaderExtendOpenOptions OpenOptions
--- @field chapter Chapter
--- @field position "top"|"bottom"
--- @field on_chapters_callback fun(): nil
--- @field on_prev_callback fun(): nil
--- @field on_next_callback fun(): nil
--- @field on_chapter_name_callback fun(): nil
--- @field is_rtl fun(): boolean|nil whether pages currently turn right to left
--- @param opts MangaReaderExtendOpenOptions
function MangaReaderExtend:create(opts)
  return MangaReaderExtend:new {
    chapter = opts.chapter,
    position = opts.position,
    on_chapters_callback = opts.on_chapters_callback,
    on_prev_callback = opts.on_prev_callback,
    on_next_callback = opts.on_next_callback,
    on_chapter_name_callback = opts.on_chapter_name_callback,
    is_rtl = opts.is_rtl,
  }
end

local BUTTON_H = px(76)

function MangaReaderExtend:init()
  local width = Screen:getWidth()
  local inner_w = width - 2 * Style.MARGIN
  local gap = Style.GAP
  local chapters_w, prev_w, next_w = px(230), px(160), px(160)
  local name_w = math.max(px(120), inner_w - chapters_w - prev_w - next_w - 3 * gap)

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
  if rtl then
    left = button("\u{2039} " .. _("NEXT"), next_w, self.on_next_callback)
    right = button(_("PREV") .. " \u{203A}", prev_w, self.on_prev_callback)
  else
    left = button("\u{2039} " .. _("PREV"), prev_w, self.on_prev_callback)
    right = button(_("NEXT") .. " \u{203A}", next_w, self.on_next_callback)
  end

  local row = HorizontalGroup:new {
    align = "center",
    button(_("CHAPTERS"), chapters_w, self.on_chapters_callback, true),
    HorizontalSpan:new { width = gap },
    left,
    HorizontalSpan:new { width = gap },
    button(self.chapter and getChapterDisplayName(self.chapter) or "", name_w, self.on_chapter_name_callback, false, px(2)),
    HorizontalSpan:new { width = gap },
    right,
  }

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
