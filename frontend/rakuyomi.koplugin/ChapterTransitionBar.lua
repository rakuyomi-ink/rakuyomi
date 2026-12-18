local BD = require("ui/bidi")
local Device = require("device")
local HorizontalGroup = require("ui/widget/horizontalgroup")
local HorizontalSpan = require("ui/widget/horizontalspan")
local FrameContainer = require("ui/widget/container/framecontainer")
local VerticalGroup = require("ui/widget/verticalgroup")
local time = require("ui/time")
local Screen = Device.screen
local _ = require("gettext+")

local Style = require("widgets/MangaStyle")
local getChapterDisplayName = require("utils/getChapterDisplayName")
local transitionLayout = require("chapters/transitionLayout")

local px = Style.px

--- A slim bar at the bottom of the page at either end of a chapter, like the
--- chapter transition pages of phone manga readers:
---
---   end of chapter                     start of chapter
---   FINISHED  Ch. 12                   START OF  Ch. 12
---   NEXT  Ch. 13                       PREVIOUS  Ch. 11
---   [ CHAPTERS ] [ NEXT CHAPTER › ]    [ ‹ PREVIOUS CHAPTER ] [ CHAPTERS ]
---
--- Paging past the last page first brings the end bar up instead of opening
--- the next chapter; paging forward again (or tapping NEXT CHAPTER) opens it.
--- Paging back from the first page does the same with the start bar and the
--- previous chapter. Leaving that page hides the bar again. The main button
--- sits on the side whose taps turn pages its way, so it follows the
--- reading direction (see chapters/transitionLayout).
---
--- It is part of the reader, not a window over it: KOReader does not pass
--- taps through a window to the reader below, so a window would block page
--- turns. Instead it is drawn with the page (a reader "view module") and
--- claims taps on its strip ahead of the page-turn zones, only while shown.
local ChapterTransitionBar = {}

--- Taps closer together than this count once, so a double tap cannot open
--- two chapters.
local TAP_COOLDOWN = time.s(1.5)

--- Space under the buttons, in px at the reference screen size.
local BOTTOM_PADDING = 22

--- @class ChapterTransitionInfo
--- @field current Chapter|nil
--- @field next Chapter|nil
--- @field previous Chapter|nil

--- @class ChapterTransitionActions
--- @field info fun(): ChapterTransitionInfo the chapters around the one being read
--- @field on_chapters fun() opens the chapter list
--- @field on_next fun() ends the chapter and opens the next one (or leaves when there is none)
--- @field on_previous fun() opens the previous chapter
--- @field on_home fun() leaves for rakuyomi's home

--- @param ui table the ReaderUI showing a rakuyomi chapter
--- @param actions ChapterTransitionActions
--- @return table bar
function ChapterTransitionBar.attach(ui, actions)
  --- `armed`: which bar is up ("end", "start" or nil).
  local bar = { visible = false, armed = nil }
  local content, bar_h, width, height, layout, built_key, buttons_top, buttons_bottom
  local last_tap = 0

  local handlers = {
    next = actions.on_next,
    finish = actions.on_next,
    previous = actions.on_previous,
    home = actions.on_home,
    chapters = actions.on_chapters,
  }

  local labels = {
    next = _("NEXT CHAPTER"),
    finish = _("FINISH"),
    previous = _("PREVIOUS CHAPTER"),
    home = _("HOME"),
    chapters = _("CHAPTERS"),
  }

  --- Whether pages turn right to left.
  local function isRtl()
    return ui.view and ui.view.inverse_reading_order or false
  end

  local function info()
    return actions.info and actions.info() or {}
  end

  --- What the bar looks like depends on these: build it again when one changes.
  local function layoutKey()
    local chapters = info()
    local target = bar.armed == "start" and chapters.previous or chapters.next
    return table.concat({
      bar.armed or "end",
      tostring(isRtl()),
      tostring(BD.mirroredUILayout()),
      chapters.current and chapters.current.id or "",
      target and target.id or "",
      Screen:getWidth(),
      Screen:getHeight(),
    }, "|")
  end

  local function infoLine(label, text, inner_w, color)
    return Style.text {
      text = label .. "  " .. text,
      size = 18,
      bold = false,
      color = color,
      max_width = inner_w,
    }
  end

  --- Builds the bar for the screen size, reading direction and chapters,
  --- and claims its strip. Done again whenever one of those changes.
  function bar.layout()
    width, height = Screen:getWidth(), Screen:getHeight()
    built_key = layoutKey()
    local kind = bar.armed or "end"
    local chapters = info()
    local target = kind == "start" and chapters.previous or chapters.next
    layout = transitionLayout.compute(kind, target ~= nil, isRtl(), BD.mirroredUILayout())

    local inner_w = width - 2 * Style.MARGIN
    local gap = Style.GAP
    local button_w = math.floor((inner_w - gap) / 2)
    local button_h = px(84)

    local function button(action, on_left)
      local text = labels[action]
      local is_primary = action == layout.primary
      -- The arrow points the way the button goes: towards its own side.
      if action == "next" or action == "previous" then
        text = on_left and ("\u{2039} " .. text) or (text .. " \u{203A}")
      end
      return Style.textButton { text = text, width = button_w, height = button_h, size = 22, dark = is_primary }
    end

    local current_name = chapters.current and getChapterDisplayName(chapters.current) or ""
    local first, second
    if kind == "end" then
      first = infoLine(_("FINISHED"), current_name, inner_w)
      second = target and infoLine(_("NEXT"), getChapterDisplayName(target), inner_w)
          or infoLine(_("NEXT"), _("No next chapter yet"), inner_w, Style.SUBTLE)
    else
      first = infoLine(_("START OF"), current_name, inner_w)
      second = target and infoLine(_("PREVIOUS"), getChapterDisplayName(target), inner_w)
          or infoLine(_("PREVIOUS"), _("This is the first chapter"), inner_w, Style.SUBTLE)
    end

    content = VerticalGroup:new {
      align = "left",
      Style.rule(width, Style.RULE_THICK),
      FrameContainer:new {
        bordersize = 0,
        background = Style.PAPER,
        padding = 0,
        padding_top = px(14),
        padding_bottom = px(BOTTOM_PADDING),
        padding_left = Style.MARGIN,
        padding_right = Style.MARGIN,
        margin = 0,
        VerticalGroup:new {
          align = "left",
          first,
          Style.vspace(px(4)),
          second,
          Style.vspace(px(14)),
          -- Sides are physical (they follow KOReader's tap zones), so the
          -- row must not be mirrored again in right-to-left UI languages.
          HorizontalGroup:new {
            align = "center",
            allow_mirroring = false,
            button(layout.left, true),
            HorizontalSpan:new { width = gap },
            button(layout.right, false),
          },
        },
      },
    }
    bar_h = content:getSize().h
    -- Where the buttons are: a tap elsewhere on the bar is not a button press.
    buttons_bottom = height - px(BOTTOM_PADDING)
    buttons_top = buttons_bottom - button_h

    ui:registerTouchZones({ {
      id = "rakuyomi_chapter_end_bar",
      ges = "tap",
      screen_zone = { ratio_x = 0, ratio_y = (height - bar_h) / height, ratio_w = 1, ratio_h = bar_h / height },
      -- Ahead of page turns and the bottom menus, so a tap on a button does
      -- only what the button says.
      overrides = { "tap_forward", "tap_backward", "readerconfigmenu_tap", "readerconfigmenu_ext_tap", "readerfooter_tap" },
      handler = function(ges)
        if not bar.visible then
          return false -- let the tap turn the page as usual
        end
        local now = time.now()
        if now - last_tap < TAP_COOLDOWN then
          return true
        end
        -- A tap that misses both buttons (the text above them, the gap
        -- between them, the edge below) does what it would without the bar,
        -- such as open the menu at the bottom of the screen.
        local y = ges.pos.y
        if y and (y < buttons_top or y > buttons_bottom) then
          return false
        end
        local action = transitionLayout.actionAt(layout, ges.pos.x, width, gap / 2)
        if not action then
          return false
        end
        last_tap = now
        handlers[action]()
        return true
      end,
    } })
  end

  --- Whether the last page is on screen: the current page in page mode, or
  --- any page drawn in continuous mode, where the last page can be short and
  --- never become the page at the top.
  function bar.lastPageShown()
    local document = ui.document
    local total = document and document:getPageCount()
    if not total then
      return false
    end
    local view = ui.view
    if view and view.page_scroll and view.page_states then
      for __, state in ipairs(view.page_states) do
        if state.page == total then
          return true
        end
      end
      return false
    end
    return ui.paging ~= nil and ui.paging.current_page == total
  end

  --- Whether the first page is on screen.
  function bar.firstPageShown()
    local view = ui.view
    if view and view.page_scroll and view.page_states then
      local first = view.page_states[1]
      return first ~= nil and first.page == 1
    end
    return ui.paging ~= nil and ui.paging.current_page == 1
  end

  -- Decided while drawing, from what is actually on screen, so the bar and
  -- its tap strip always agree with the page shown, including the page a
  -- chapter opens on.
  function bar.paintTo(_self, bb, x, y)
    if bar.armed == "end" and not bar.lastPageShown() then
      bar.armed = nil
    elseif bar.armed == "start" and not bar.firstPageShown() then
      bar.armed = nil
    end
    bar.visible = bar.armed ~= nil
    if bar.visible then
      if built_key ~= layoutKey() then
        bar.layout()
      end
      content:paintTo(bb, x, y + height - bar_h)
    end
  end

  local function arm(kind)
    if bar.armed == kind then
      return false
    end
    bar.armed = kind
    bar.layout()
    require("ui/uimanager"):setDirty(ui.dialog or ui, "ui")
    return true
  end

  --- Called when the reader pages past the last page. The first time, it
  --- brings the end bar up and returns true, so the next chapter does not
  --- open yet; once the bar is up it returns false and the chapter ends as
  --- usual.
  function bar.showEndOnce()
    return arm("end")
  end

  --- The same for paging back from the first page, with the start bar.
  function bar.showStartOnce()
    return arm("start")
  end

  --- Whether the end bar is up.
  function bar.endShown()
    return bar.armed == "end"
  end

  bar.layout()
  ui.view:registerViewModule("rakuyomi_chapter_end_bar", bar)
  return bar
end

return ChapterTransitionBar
