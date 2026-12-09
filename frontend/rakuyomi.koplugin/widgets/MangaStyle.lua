local Blitbuffer = require("ffi/blitbuffer")
local CenterContainer = require("ui/widget/container/centercontainer")
local Font = require("ui/font")
local FrameContainer = require("ui/widget/container/framecontainer")
local Geom = require("ui/geometry")
local GestureRange = require("ui/gesturerange")
local HorizontalGroup = require("ui/widget/horizontalgroup")
local HorizontalSpan = require("ui/widget/horizontalspan")
local IconWidget = require("ui/widget/iconwidget")
local ImageWidget = require("ui/widget/imagewidget")
local InputContainer = require("ui/widget/container/inputcontainer")
local LeftContainer = require("ui/widget/container/leftcontainer")
local LineWidget = require("ui/widget/linewidget")
local OverlapGroup = require("ui/widget/overlapgroup")
local TextWidget = require("ui/widget/textwidget")
local VerticalGroup = require("ui/widget/verticalgroup")
local VerticalSpan = require("ui/widget/verticalspan")
local Screen = require("device").screen
local T = require("ffi/util").template
local _ = require("gettext+")

--- The manga look shared by the redesigned screens: black ink on white
--- paper, thick rules, comic-panel frames with a hard shadow, black tags.
---
--- Sizes are written in pixels of a 300 ppi Kindle and turned into real
--- pixels by screen density, so text and buttons are the same physical size
--- on every Kindle: a bigger screen shows more rows, not bigger text.
local MangaStyle = {}

MangaStyle.INK = Blitbuffer.COLOR_BLACK
MangaStyle.PAPER = Blitbuffer.COLOR_WHITE
MangaStyle.SUBTLE = Blitbuffer.COLOR_DARK_GRAY
--- Lines and text of a button that does nothing right now.
MangaStyle.FADED = Blitbuffer.COLOR_LIGHT_GRAY

--- @param px number size in pixels of a 300 ppi screen
--- @return number pixels on this screen
function MangaStyle.px(px)
  return Screen:scaleByDPI(px * 160 / 300)
end

local px = MangaStyle.px

-- The same sizes as the mock, in 300 ppi pixels.
MangaStyle.MARGIN = px(40)
MangaStyle.RULE_THICK = px(8)
MangaStyle.RULE = px(3)
MangaStyle.BORDER = px(5)
MangaStyle.BUTTON = px(88)
MangaStyle.ICON = px(44)
MangaStyle.SHADOW = px(10)
MangaStyle.GAP = px(16)

local REGULAR_FONT = "NotoSans-Regular.ttf"
local BOLD_FONT = "NotoSans-Bold.ttf"

--- Font:getFace scales the size it is given by screen size; this undoes that
--- so the text ends up `size` pixels of a 300 ppi screen tall.
--- @param size number
--- @param bold boolean|nil
function MangaStyle.face(size, bold)
  local wanted = px(size)
  local font_scale = Screen:scaleBySize(1000) / 1000
  return Font:getFace(bold and BOLD_FONT or REGULAR_FONT, math.max(1, math.floor(wanted / font_scale + 0.5)))
end

--- One line of text, cut with "…" when longer than `max_width`.
--- @param options { text: string, size: number, bold: boolean|nil, color: any|nil, max_width: number|nil }
function MangaStyle.text(options)
  return TextWidget:new {
    text = options.text,
    face = MangaStyle.face(options.size, options.bold),
    fgcolor = options.color or MangaStyle.INK,
    max_width = options.max_width,
    padding = 0,
  }
end

--- `text` in capitals, accented and other non-ASCII letters included
--- (Lua's own string.upper only changes a to z).
--- @param text string|nil
--- @return string
function MangaStyle.upper(text)
  text = text or ""
  local ok, Utf8Proc = pcall(require, "ffi/utf8proc")
  if ok and Utf8Proc.uppercase_dumb then
    local done, upper = pcall(Utf8Proc.uppercase_dumb, text)
    if done and upper then
      return upper
    end
  end
  return text:upper()
end

--- A full-width black rule.
function MangaStyle.rule(width, thickness)
  return LineWidget:new {
    dimen = Geom:new { w = width, h = thickness or MangaStyle.RULE },
    background = MangaStyle.INK,
  }
end

function MangaStyle.vspace(height)
  return VerticalSpan:new { width = height }
end

--- Wraps a widget so tapping it runs `on_tap` and holding it runs `on_hold`.
local Tappable = InputContainer:extend {
  on_tap = nil,
  on_hold = nil,
}

function Tappable:init()
  local size = self[1]:getSize()
  self.dimen = Geom:new { x = 0, y = 0, w = size.w, h = size.h }
  self.ges_events = {
    Tap = { GestureRange:new { ges = "tap", range = function() return self.dimen end } },
  }
  if self.on_hold then
    self.ges_events.Hold = { GestureRange:new { ges = "hold", range = function() return self.dimen end } }
  end
end

--- KOReader hands a matched tap to every widget inside the one it matched,
--- wherever the finger was: a button inside a tappable row would get the
--- row's taps. So each Tappable only takes taps that land on itself.
local function landsOn(self, ges)
  return ges == nil or ges.pos == nil or ges.pos:intersectWith(self.dimen)
end

function Tappable:onTap(_args, ges)
  if not landsOn(self, ges) then
    return false
  end
  if self.on_tap then
    self.on_tap()
  end
  return true
end

function Tappable:onHold(_args, ges)
  if not landsOn(self, ges) or not self.on_hold then
    return false
  end
  self.on_hold()
  return true
end

--- @param on_hold fun()|nil
function MangaStyle.tappable(widget, on_tap, on_hold)
  return Tappable:new { on_tap = on_tap, on_hold = on_hold, widget }
end

--- A square framed button with a KOReader icon. `dark` gives a black
--- button with a white icon.
--- @param options { icon: string, on_tap: fun(), dark: boolean|nil, size: number|nil }
function MangaStyle.iconButton(options)
  local size = options.size or MangaStyle.BUTTON
  local inner = size - 2 * MangaStyle.BORDER
  local button = FrameContainer:new {
    bordersize = MangaStyle.BORDER,
    color = MangaStyle.INK,
    background = options.dark and MangaStyle.INK or MangaStyle.PAPER,
    padding = 0,
    margin = 0,
    CenterContainer:new {
      dimen = Geom:new { w = inner, h = inner },
      IconWidget:new {
        icon = options.icon,
        width = MangaStyle.ICON,
        height = MangaStyle.ICON,
        invert = options.dark or nil,
      },
    },
  }
  return MangaStyle.tappable(button, options.on_tap)
end

--- A framed box with centred text, black when `dark`. Used for tabs and
--- action buttons.
--- @param options { text: string, width: number, height: number, dark: boolean|nil, size: number|nil, border: number|nil, on_tap: fun()|nil }
function MangaStyle.textButton(options)
  local border = options.border or MangaStyle.BORDER
  -- `faded`: grey, for a button that does nothing right now.
  local ink = options.faded and MangaStyle.FADED or MangaStyle.INK
  local box = FrameContainer:new {
    bordersize = border,
    color = ink,
    background = options.dark and MangaStyle.INK or MangaStyle.PAPER,
    padding = 0,
    margin = 0,
    CenterContainer:new {
      dimen = Geom:new { w = options.width - 2 * border, h = options.height - 2 * border },
      MangaStyle.text {
        text = options.text,
        size = options.size or 24,
        bold = true,
        color = options.dark and MangaStyle.PAPER or ink,
        max_width = options.width - 2 * border - px(12),
      },
    },
  }
  if options.on_tap then
    return MangaStyle.tappable(box, options.on_tap)
  end
  return box
end

--- A tag such as "12 NEW": filled black, or white with a black frame when
--- `outline`, or filled grey when `soft` (a quieter stamp, READ next to
--- RESUME). Square, like every other frame.
--- @param text string
--- @param outline boolean|nil
--- @param soft boolean|nil
function MangaStyle.tag(text, outline, soft)
  local background = MangaStyle.INK
  if outline then
    background = MangaStyle.PAPER
  elseif soft then
    background = MangaStyle.SUBTLE
  end
  return FrameContainer:new {
    bordersize = outline and px(3) or 0,
    color = MangaStyle.INK,
    background = background,
    padding = px(8),
    padding_left = px(14),
    padding_right = px(14),
    margin = 0,
    MangaStyle.text {
      text = text,
      size = 24,
      bold = true,
      color = outline and MangaStyle.INK or MangaStyle.PAPER,
    },
  }
end

--- A solid black block of `width` x `height`, offset down and right by
--- `shadow`: the hard shadow behind panels and popups.
local function shadowBlock(width, height, shadow)
  return FrameContainer:new {
    bordersize = 0,
    padding = 0,
    margin = 0,
    background = MangaStyle.INK,
    overlap_offset = { shadow, shadow },
    CenterContainer:new { dimen = Geom:new { w = width, h = height }, VerticalSpan:new { width = 0 } },
  }
end

--- Gives a KOReader popup (InfoMessage, ConfirmBox) the manga look after it
--- is built: square corners, a thick black frame and a hard shadow. Its
--- behaviour is untouched. Safe to call more than once.
function MangaStyle.stylePopup(popup)
  local movable = popup.movable
  if not movable or movable._manga_styled or not movable[1] then
    return
  end
  local frame = movable[1]
  frame.radius = 0
  frame.bordersize = MangaStyle.BORDER
  frame.color = MangaStyle.INK
  local size = frame:getSize()
  movable[1] = OverlapGroup:new {
    allow_mirroring = false,
    dimen = Geom:new { w = size.w + MangaStyle.SHADOW, h = size.h + MangaStyle.SHADOW },
    shadowBlock(size.w, size.h, MangaStyle.SHADOW),
    frame,
  }
  movable._manga_styled = true
end

--- A comic panel: `content` in a thick black frame with a hard black shadow
--- down and to the right. `width` and `height` include the frame, not the
--- shadow.
--- @param shadow number|nil defaults to MangaStyle.SHADOW
function MangaStyle.panel(content, width, height, shadow)
  shadow = shadow or MangaStyle.SHADOW
  local framed = FrameContainer:new {
    bordersize = MangaStyle.BORDER,
    color = MangaStyle.INK,
    background = MangaStyle.PAPER,
    padding = 0,
    margin = 0,
    CenterContainer:new {
      dimen = Geom:new { w = width - 2 * MangaStyle.BORDER, h = height - 2 * MangaStyle.BORDER },
      content,
    },
  }
  return OverlapGroup:new {
    allow_mirroring = false,
    dimen = Geom:new { w = width + shadow, h = height + shadow },
    shadowBlock(width, height, shadow),
    framed,
  }
end

-- ---------------------------------------------------------------------------
-- Pieces shared by every redesigned screen
-- ---------------------------------------------------------------------------

--- Turns a "file://" cover address into a path, or nil.
--- @param cover string|nil
function MangaStyle.coverPath(cover)
  if type(cover) ~= "string" or not cover:match("^file://") then
    return nil
  end
  local path = cover:gsub("^file://", ""):gsub("%%(%x%x)", function(hex)
    return string.char(tonumber(hex, 16))
  end)
  return path
end

-- Covers already scaled to the size they are drawn at, most recent last.
-- KOReader's own image cache would keep each cover at full size and scale
-- a new copy on every redraw; these small copies are kept instead. Dropping
-- an old one is safe: a bitmap frees itself once nothing draws it.
local COVER_CACHE_SIZE = 60
local cover_cache = {}
local cover_order = {}

--- The cover at `path`, scaled to fit `w` x `h` keeping its shape, or nil
--- when it cannot be read.
local function scaledCover(path, w, h)
  local key = path .. "|" .. w .. "x" .. h
  local cached = cover_cache[key]
  if cached then
    return cached
  end
  local RenderImage = require("ui/renderimage")
  local full = RenderImage:renderImageFile(path, false)
  if not full then
    return nil
  end
  local full_w, full_h = full:getWidth(), full:getHeight()
  local scale = math.min(w / full_w, h / full_h)
  local bb = RenderImage:scaleBlitBuffer(full,
    math.max(1, math.floor(full_w * scale)), math.max(1, math.floor(full_h * scale)), true)
  cover_cache[key] = bb
  table.insert(cover_order, key)
  if #cover_order > COVER_CACHE_SIZE then
    cover_cache[table.remove(cover_order, 1)] = nil
  end
  return bb
end

--- Frees every cached cover. Called when rakuyomi closes, so its covers do
--- not stay in memory while KOReader keeps running.
function MangaStyle.clearCoverCache()
  for key, bb in pairs(cover_cache) do
    if bb.free then
      bb:free()
    end
    cover_cache[key] = nil
  end
  cover_order = {}
end

--- The first character of `text`, whole even when it takes several bytes
--- (Japanese, accented letters).
local function firstCharacter(text)
  return (text or ""):match("^[%z\1-\127\194-\244][\128-\191]*") or "?"
end

--- A cover image in a black frame, or the first letter of `title` on white
--- when there is no saved cover. White rather than grey: e-ink can only
--- show mid grey as a dither pattern.
--- @param cover string|nil the manga's "file://" cover address
function MangaStyle.cover(cover, title, w, h)
  local inner_w, inner_h = w - 2 * px(4), h - 2 * px(4)
  local content
  local path = MangaStyle.coverPath(cover)
  local bb = path and scaledCover(path, inner_w, inner_h)
  if bb then
    content = ImageWidget:new {
      image = bb,
      -- Shared through the cache above: never freed by the widget.
      image_disposable = false,
    }
  else
    content = FrameContainer:new {
      bordersize = 0,
      padding = 0,
      background = MangaStyle.PAPER,
      CenterContainer:new {
        dimen = Geom:new { w = inner_w, h = inner_h },
        MangaStyle.text { text = MangaStyle.upper(firstCharacter(title)), size = 30, bold = true },
      },
    }
  end
  return FrameContainer:new {
    bordersize = px(4),
    color = MangaStyle.INK,
    background = MangaStyle.PAPER,
    padding = 0,
    margin = 0,
    CenterContainer:new { dimen = Geom:new { w = inner_w, h = inner_h }, content },
  }
end

--- The bar at the top of every screen: a back arrow and a label, or the
--- RAKUYOMI wordmark, then buttons on the right, over a thick rule.
--- @param options { width: number, label: string|nil, on_back: fun()|nil, buttons: table|nil }
function MangaStyle.titleBar(options)
  local width = options.width
  local inner_w = width - 2 * MangaStyle.MARGIN
  local buttons = HorizontalGroup:new { align = "center" }
  for i, button in ipairs(options.buttons or {}) do
    if i > 1 then
      table.insert(buttons, HorizontalSpan:new { width = MangaStyle.GAP })
    end
    table.insert(buttons, button)
  end
  local room = inner_w - buttons:getSize().w - MangaStyle.GAP

  local left
  if options.on_back then
    local back = MangaStyle.iconButton { icon = "chevron.left", on_tap = options.on_back }
    left = HorizontalGroup:new {
      align = "center",
      back,
      HorizontalSpan:new { width = MangaStyle.GAP },
      MangaStyle.text {
        text = MangaStyle.upper(options.label),
        size = 30,
        bold = true,
        max_width = room - back:getSize().w - MangaStyle.GAP,
      },
    }
  else
    left = MangaStyle.text { text = options.label or "RAKUYOMI", size = 60, bold = true, max_width = room }
  end

  return VerticalGroup:new {
    align = "left",
    MangaStyle.vspace(px(12)),
    MangaStyle.statusStrip(width),
    -- Clear room between the status strip and the title bar's buttons.
    MangaStyle.vspace(px(22)),
    MangaStyle.rule(width, px(2)),
    MangaStyle.vspace(px(22)),
    HorizontalGroup:new {
      align = "center",
      HorizontalSpan:new { width = MangaStyle.MARGIN },
      LeftContainer:new { dimen = Geom:new { w = room + MangaStyle.GAP, h = MangaStyle.BUTTON }, left },
      buttons,
    },
    MangaStyle.vspace(px(20)),
    MangaStyle.rule(width, MangaStyle.RULE_THICK),
  }
end

--- Height of the status strip above the title bar.
MangaStyle.STATUS_HEIGHT = px(44)

--- The time, as KOReader shows it (12 or 24 hours, from its setting).
local function clockText()
  local datetime = require("datetime")
  return datetime.secondsToHour(os.time(), G_reader_settings:isTrue("twelve_hour_clock"))
end

--- Wi-Fi and battery, with the symbols KOReader's own status bar uses.
local function statusText()
  local parts = {}
  local NetworkMgr = require("ui/network/manager")
  -- Wi-Fi on / off, from KOReader's icon font.
  table.insert(parts, NetworkMgr:isWifiOn() and "\u{ECA8}" or "\u{ECA9}")
  local Device = require("device")
  if Device:hasBattery() then
    local powerd = Device:getPowerDevice()
    local level = powerd:getCapacity()
    local charging = powerd:isCharging()
    local symbol = powerd:getBatterySymbol(powerd:isCharged(), charging, level)
    table.insert(parts, symbol .. " " .. level .. "%")
  end
  return table.concat(parts, "   ")
end

--- A slim row with the clock on the left, and Wi-Fi and battery on the
--- right: rakuyomi's own status bar, so no other plugin's has to show
--- through.
function MangaStyle.statusStrip(width)
  local inner_w = width - 2 * MangaStyle.MARGIN
  local right = MangaStyle.text { text = statusText(), size = 22, bold = true, max_width = math.floor(inner_w / 2) }
  local left_w = inner_w - right:getSize().w
  return HorizontalGroup:new {
    align = "center",
    HorizontalSpan:new { width = MangaStyle.MARGIN },
    LeftContainer:new {
      dimen = Geom:new { w = left_w, h = MangaStyle.STATUS_HEIGHT },
      MangaStyle.text { text = clockText(), size = 22, bold = true, max_width = left_w },
    },
    right,
  }
end

--- Keeps a screen's status strip current: redraws it on the next minute
--- and every minute after, while `widget` is shown and the Kindle awake.
--- `redraw` must rebuild the screen; only the strip is refreshed on the
--- display, so nothing else flickers.
function MangaStyle.startClock(widget, redraw)
  local UIManager = require("ui/uimanager")
  if widget._manga_clock then
    UIManager:unschedule(widget._manga_clock)
  end
  local function tick()
    widget._manga_clock = nil
    if not UIManager:isWidgetShown(widget) then
      return
    end
    local Device = require("device")
    if not Device.screen_saver_mode then
      redraw()
      UIManager:setDirty(widget, function()
        return "ui", Geom:new { x = 0, y = 0, w = Screen:getWidth(), h = MangaStyle.STATUS_HEIGHT + px(14) }
      end)
    end
    widget._manga_clock = tick
    UIManager:scheduleIn(60 - os.time() % 60 + 1, tick)
  end
  widget._manga_clock = tick
  UIManager:scheduleIn(60 - os.time() % 60 + 1, tick)
end

--- Keeps the status strip of a `titleBar` built for `width` current on a
--- screen that is not a MangaList: only the strip is rebuilt each minute.
function MangaStyle.keepBarClock(widget, bar, width)
  MangaStyle.startClock(widget, function()
    if bar[2] and bar[2].free then
      bar[2]:free()
    end
    bar[2] = MangaStyle.statusStrip(width)
  end)
end

--- Stops the clock started by startClock.
function MangaStyle.stopClock(widget)
  if widget._manga_clock then
    require("ui/uimanager"):unschedule(widget._manga_clock)
    widget._manga_clock = nil
  end
end

local PAGER_BUTTON_W = px(100)
local PAGER_BUTTON_H = px(84)
local PAGER_GAP = px(12)

--- Asks for a page number and goes there.
local function askForPage(page_count, on_go)
  local UIManager = require("ui/uimanager")
  local InputDialog = require("ui/widget/inputdialog")
  local dialog
  dialog = InputDialog:new {
    title = string.format(_("Go to page (1 to %d)"), page_count),
    input_type = "number",
    buttons = { {
      { text = _("Cancel"), id = "close", callback = function() UIManager:close(dialog) end },
      {
        text = _("Go"),
        is_enter_default = true,
        callback = function()
          local page = tonumber(dialog:getInputText())
          UIManager:close(dialog)
          if page then
            on_go(math.min(math.max(1, math.floor(page)), page_count))
          end
        end,
      },
    } },
  }
  UIManager:show(dialog)
  dialog:onShowKeyboard()
end

--- One pager button: faded and inert when it has nowhere to go.
local function pagerButton(text, target, current, dark, on_go)
  local enabled = target ~= current
  local button = MangaStyle.textButton {
    text = text,
    width = PAGER_BUTTON_W,
    height = PAGER_BUTTON_H,
    size = 34,
    dark = dark and enabled,
    faded = not enabled,
    on_tap = enabled and function() on_go(target) end or nil,
  }
  return button
end

--- The bar at the bottom of every list:
---   [ « ] [ ‹ ]   PAGE x OF y   [ › ] [ » ]
--- « and » go to the first and last page; tapping the label asks for a
--- page number. Buttons with nowhere to go are faded.
--- @param options { width: number, page: number, page_count: number, on_go: fun(page: number) }
function MangaStyle.pager(options)
  local width = options.width
  local page, page_count = options.page, math.max(1, options.page_count or 1)
  local on_go = options.on_go
  local label_w = width - 2 * MangaStyle.MARGIN - 4 * PAGER_BUTTON_W - 2 * PAGER_GAP
  local label = CenterContainer:new {
    dimen = Geom:new { w = label_w, h = PAGER_BUTTON_H },
    MangaStyle.text {
      text = T(_("PAGE %1 OF %2"), page, page_count),
      size = 26,
      bold = true,
      max_width = label_w,
    },
  }
  if page_count > 1 then
    label = MangaStyle.tappable(label, function() askForPage(page_count, on_go) end)
  end
  return VerticalGroup:new {
    align = "left",
    MangaStyle.rule(width, MangaStyle.RULE_THICK),
    MangaStyle.vspace(px(16)),
    HorizontalGroup:new {
      align = "center",
      HorizontalSpan:new { width = MangaStyle.MARGIN },
      pagerButton("\u{00AB}", 1, page, false, on_go),
      HorizontalSpan:new { width = PAGER_GAP },
      pagerButton("\u{2039}", math.max(1, page - 1), page, false, on_go),
      label,
      pagerButton("\u{203A}", math.min(page_count, page + 1), page, true, on_go),
      HorizontalSpan:new { width = PAGER_GAP },
      pagerButton("\u{00BB}", page_count, page, false, on_go),
    },
    MangaStyle.vspace(px(26)),
  }
end

local CHIP_HEIGHT = px(64)

--- Action chips, such as "RESUME CH. 12", as an even grid that fills
--- `width`: two equal chips a row, and an odd last chip across the whole
--- row, so no row is left ragged.
--- @param chips { text: string, on_tap: fun(), dark: boolean|nil }[]
function MangaStyle.chips(chips, width)
  local gap = MangaStyle.GAP
  local half = math.floor((width - gap) / 2)
  local rows = VerticalGroup:new { align = "left" }
  local function chip(c, w)
    return MangaStyle.textButton {
      text = c.text,
      width = w,
      height = CHIP_HEIGHT,
      size = 22,
      border = px(4),
      dark = c.dark,
      on_tap = c.on_tap,
    }
  end
  local i = 1
  while i <= #chips do
    if i > 1 then
      table.insert(rows, MangaStyle.vspace(px(12)))
    end
    if i == #chips then
      table.insert(rows, chip(chips[i], width))
      i = i + 1
    else
      table.insert(rows, HorizontalGroup:new {
        align = "center",
        chip(chips[i], half),
        HorizontalSpan:new { width = width - 2 * half },
        chip(chips[i + 1], half),
      })
      i = i + 2
    end
  end
  return rows
end

--- Rotates the screen the way KOReader's reader or file manager does, for
--- a rotation asked for while a rakuyomi screen is on top (the screen below
--- never gets that request). Over an open chapter the reader turns too, so
--- its pages are laid out again for the new orientation. Returns true when
--- the screen turned.
function MangaStyle.rotate(mode)
  if mode == nil or mode == Screen:getRotationMode() then
    return false
  end
  local ReaderUI = require("apps/reader/readerui")
  local FileManager = require("apps/filemanager/filemanager")
  if ReaderUI.instance and ReaderUI.instance.view then
    ReaderUI.instance.view:onSetRotationMode(mode)
  elseif FileManager.instance then
    FileManager.instance:onSetRotationMode(mode)
  else
    Screen:setRotationMode(mode)
  end
  return true
end

return MangaStyle
