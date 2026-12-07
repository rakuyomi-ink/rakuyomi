local Device = require("device")
local HorizontalGroup = require("ui/widget/horizontalgroup")
local HorizontalSpan = require("ui/widget/horizontalspan")
local FrameContainer = require("ui/widget/container/framecontainer")
local VerticalGroup = require("ui/widget/verticalgroup")
local time = require("ui/time")
local Screen = Device.screen
local _ = require("gettext+")

local Style = require("widgets/MangaStyle")

local px = Style.px

--- A slim bar at the bottom of a chapter's last page:
---   [ ‹ CHAPTERS ]   [ NEXT CHAPTER › ]
--- The last page first shows in full. Paging forward once more brings the
--- bar up instead of opening the next chapter; paging forward again (or
--- tapping NEXT CHAPTER) opens it. Leaving the last page hides it again.
---
--- It is part of the reader, not a window over it: KOReader does not pass
--- taps through a window to the reader below, so a window would block page
--- turns. Instead it is drawn with the page (a reader "view module") and
--- claims taps on its strip ahead of the page-turn zones, only while shown.
local ChapterEndBar = {}

--- Taps closer together than this count once, so a double tap cannot open
--- two chapters.
local TAP_COOLDOWN = time.s(1.5)

--- @param ui table the ReaderUI showing a rakuyomi chapter
--- @param actions { on_chapters: fun(), on_next: fun() }
--- @return table bar
function ChapterEndBar.attach(ui, actions)
  local bar = { visible = false, armed = false }
  local content, bar_h, width, height
  local last_tap = 0

  --- Builds the bar for the current screen size and claims its strip.
  --- Done again when the screen rotates.
  function bar.layout()
    width, height = Screen:getWidth(), Screen:getHeight()
    local gap = Style.GAP
    local button_w = math.floor((width - 2 * Style.MARGIN - gap) / 2)
    local button_h = px(84)
    content = VerticalGroup:new {
      align = "left",
      Style.rule(width, Style.RULE_THICK),
      FrameContainer:new {
        bordersize = 0,
        background = Style.PAPER,
        padding = 0,
        padding_top = px(18),
        padding_bottom = px(22),
        padding_left = Style.MARGIN,
        padding_right = Style.MARGIN,
        margin = 0,
        HorizontalGroup:new {
          align = "center",
          Style.textButton { text = "\u{2039} " .. _("CHAPTERS"), width = button_w, height = button_h, size = 24 },
          HorizontalSpan:new { width = gap },
          Style.textButton { text = _("NEXT CHAPTER") .. " \u{203A}", width = button_w, height = button_h, size = 24, dark = true },
        },
      },
    }
    bar_h = content:getSize().h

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
        last_tap = now
        if ges.pos.x < width / 2 then
          actions.on_chapters()
        else
          actions.on_next()
        end
        return true
      end,
    } })
  end

  --- Whether the last page is on screen: the current page in page mode, or
  --- any page drawn in continuous mode, where the last page can be short and
  --- never become the page at the top.
  local function lastPageShown()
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

  -- Decided while drawing, from what is actually on screen, so the bar and
  -- its tap strip always agree with the page shown, including the page a
  -- chapter opens on.
  function bar.paintTo(_self, bb, x, y)
    if not lastPageShown() then
      bar.armed = false
    end
    bar.visible = bar.armed
    if bar.visible then
      content:paintTo(bb, x, y + height - bar_h)
    end
  end

  --- Called when the reader pages past the last page. The first time, it
  --- brings the bar up and returns true, so the next chapter does not open
  --- yet; once the bar is up it returns false and the chapter ends as usual.
  function bar.showOnce()
    if bar.armed then
      return false
    end
    bar.armed = true
    require("ui/uimanager"):setDirty(ui.dialog or ui, "ui")
    return true
  end

  bar.layout()
  ui.view:registerViewModule("rakuyomi_chapter_end_bar", bar)
  return bar
end

return ChapterEndBar
