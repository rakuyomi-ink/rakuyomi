local Blitbuffer = require("ffi/blitbuffer")
local Device = require("device")
local Font = require("ui/font")
local FocusManager = require("widgets/FocusManagerWithTopZone")
local FrameContainer = require("ui/widget/container/framecontainer")
local GestureRange = require("ui/gesturerange")
local HorizontalGroup = require("ui/widget/horizontalgroup")
local HorizontalSpan = require("ui/widget/horizontalspan")
local ScrollTextWidget = require("ui/widget/scrolltextwidget")
local TextViewer = require("ui/widget/textviewer")
local ProgressWidget = require("ui/widget/progresswidget")
local Size = require("ui/size")
local TextBoxWidget = require("ui/widget/textboxwidget")
local UIManager = require("ui/uimanager")
local VerticalGroup = require("ui/widget/verticalgroup")
local InfoMessage = require("widgets/MangaNotice")
local Trapper = require("ui/trapper")
local _ = require("gettext+")
local NetworkMgr = require("ui/network/manager")
local Screen = Device.screen
local Style = require("widgets/MangaStyle")
local T = require("ffi/util").template

local LoadingDialog = require("LoadingDialog")
local Backend = require("Backend")
local ErrorDialog = require("ErrorDialog")
local timeAgo = require("utils/timeAgo")
local Geom = require("ui/geometry")
local LeftContainer = require("ui/widget/container/leftcontainer")

-- Sources write descriptions in Markdown; show them as plain text.
local plainDescription = require("utils/plainMarkdown")

local function parse_iso8601(str)
  local year, month, day, hour, min, sec =
      str:match("(%d+)%-(%d+)%-(%d+)T(%d+):(%d+):(%d+)")

  if not year then
    return nil
  end

  return os.time({
    year = year,
    month = month,
    day = day,
    hour = hour,
    min = min,
    sec = sec,
    isdst = false,
  })
end

--- @class FocusManager
--- @field key_events table<string, any>
--- @field ges_events table<string, any>
--- @field dimen boolean
--- @field close_callback fun() | nil
--- @field new fun(self: FocusManager): FocusManager

--- @class MangaInfoWidget : FocusManager
--- @field padding any
--- @field raw_manga Manga
--- @field manga MManga|nil
--- @field per_read number|nil
--- @field on_return_callback fun()|nil
--- @field from_chapter_list boolean|nil opened from the manga's own chapter list
local MangaInfoWidget = FocusManager:extend {
  padding = Size.padding.fullscreen,
  raw_manga = nil,
  manga = nil,
  per_read = nil,
  on_return_callback = nil,
}

function MangaInfoWidget:init()
  self.updated = nil
  self.layout = {}

  self.small_font_face = Font:getFace("smallffont")
  self.medium_font_face = Font:getFace("ffont")
  self.large_font_face = Font:getFace("largeffont")

  if Device:hasKeys() then
    self.key_events.Close = { { Device.input.group.Back } }
  end
  if Device:isTouchDevice() then
    self.ges_events.Swipe = {
      GestureRange:new {
        ges = "swipe",
        range = function() return self.dimen end,
      }
    }
    self.ges_events.MultiSwipe = {
      GestureRange:new {
        ges = "multiswipe",
        range = function() return self.dimen end,
      }
    }
  end

  local screen_size = Screen:getSize()
  self.covers_fullscreen = true -- hint for UIManager:_repaint()
  self[1] = FrameContainer:new {
    width = screen_size.w,
    height = screen_size.h,
    background = Blitbuffer.COLOR_WHITE,
    bordersize = 0,
    padding = 0,
    self:getStatusContent(screen_size.w, self.manga),
  }

  self.dithered = true
end

--- Opens this manga's chapter list, as the old ☰ button did. Opened from
--- that list, it goes back to it instead of opening another one, so Back
--- never walks through the same screens twice.
function MangaInfoWidget:openChapters()
  if self.from_chapter_list then
    self:onClose()
    return
  end
  local raw_manga = self.raw_manga
  local on_return_callback = self.on_return_callback
  local ChapterListing = require("ChapterListing")
  Trapper:wrap(function()
    local onReturnCallback = function()
      Trapper:wrap(function()
        self:fetchAndShow(raw_manga, on_return_callback)
      end)
    end
    if ChapterListing:fetchAndShow(raw_manga, onReturnCallback, true) then
      self:onClose(false)
    end
  end)
end

--- One framed box of the facts row: a small grey label over a bold value.
local function factBox(label, value, w)
  local inner_w = w - 2 * Style.px(4) - 2 * Style.px(10)
  return FrameContainer:new {
    bordersize = Style.px(4),
    color = Style.INK,
    background = Style.PAPER,
    padding = Style.px(10),
    margin = 0,
    -- A fixed width, so the three boxes fill the row evenly.
    LeftContainer:new {
      dimen = Geom:new { w = inner_w, h = Style.px(76) },
      VerticalGroup:new {
        align = "left",
        Style.text { text = label, size = 20, bold = true, color = Style.SUBTLE, max_width = inner_w },
        Style.vspace(Style.px(4)),
        Style.text { text = value, size = 26, bold = true, max_width = inner_w },
      },
    },
  }
end

--- The page in the manga look: title bar, cover and facts, then the
--- description filling the rest of the screen.
--- @param manga MManga
function MangaInfoWidget:getStatusContent(width, manga)
  local height = Screen:getHeight()
  local margin = Style.MARGIN
  local inner_w = width - 2 * margin
  local px = Style.px

  local bar = Style.titleBar {
    width = width,
    label = _("Details"),
    on_back = function() self:onClose() end,
    buttons = {
      Style.textButton {
        text = _("CHAPTERS"),
        width = px(220),
        height = Style.BUTTON,
        size = 22,
        dark = true,
        on_tap = function() self:openChapters() end,
      },
    },
  }

  -- Cover and the facts about the manga beside it.
  local landscape = Screen:getScreenMode() == "landscape"
  local cover_w = landscape and px(150) or px(210)
  local cover_h = math.floor(cover_w * 1.45)
  local text_w = inner_w - cover_w - px(26)

  -- The title wraps, up to about half the cover's height, then ends in "…".
  local title_max_h = math.floor(cover_h * 0.45)
  local title = TextBoxWidget:new { text = manga.title or "", face = Style.face(34, true), width = text_w }
  if title:getSize().h > title_max_h then
    title:free()
    title = TextBoxWidget:new {
      text = manga.title or "",
      face = Style.face(34, true),
      width = text_w,
      height = title_max_h,
      height_adjust = true,
      height_overflow_show_ellipsis = true,
    }
  end
  local info = VerticalGroup:new {
    align = "left",
    title,
    Style.vspace(px(10)),
  }
  local people = {}
  if manga.author and manga.author ~= "" then table.insert(people, manga.author) end
  if manga.artist and manga.artist ~= "" and manga.artist ~= manga.author then table.insert(people, manga.artist) end
  if #people > 0 then
    table.insert(info, Style.text { text = table.concat(people, " · "), size = 24, color = Style.SUBTLE, max_width = text_w })
    table.insert(info, Style.vspace(px(8)))
  end
  if manga.tags ~= nil and #manga.tags > 0 then
    table.insert(info, Style.text { text = table.concat(manga.tags, " · "), size = 22, color = Style.SUBTLE, max_width = text_w })
    table.insert(info, Style.vspace(px(14)))
  end

  local read = self.per_read or 0
  table.insert(info, Style.text {
    text = T(_("%1\xE2\x80\xAF% READ"), string.format("%1.f", read * 100)),
    size = 22,
    bold = true,
  })
  table.insert(info, Style.vspace(px(6)))
  table.insert(info, ProgressWidget:new {
    width = text_w,
    height = px(16),
    percentage = read,
    margin_h = 0,
    margin_v = 0,
    radius = 0,
    bordersize = px(3),
    bordercolor = Style.INK,
    fillcolor = Style.INK,
    ticks = nil,
    last = nil,
  })
  if manga.last_read ~= nil then
    local ts = parse_iso8601(manga.last_read)
    table.insert(info, Style.vspace(px(8)))
    table.insert(info, Style.text {
      text = T(_("Last read %1"), ts and timeAgo(ts) or _("N/A")),
      size = 22,
      color = Style.SUBTLE,
      max_width = text_w,
    })
  end

  local header = HorizontalGroup:new {
    align = "top",
    HorizontalSpan:new { width = margin },
    Style.cover(manga.url, manga.title, cover_w, cover_h),
    HorizontalSpan:new { width = px(26) },
    info,
  }

  -- Status, content rating and last update as framed boxes, a third of
  -- the row each. A fact the source does not give is left out rather than
  -- shown as N/A.
  local fact_list = {}
  if manga.status ~= nil and manga.status ~= PublishingStatus.Unknown then
    table.insert(fact_list, { _("STATUS"), self:getStatus(manga) })
  end
  if manga.nsfw == MangaContentRating.Safe or manga.nsfw == MangaContentRating.Suggestive
      or manga.nsfw == MangaContentRating.Nsfw then
    table.insert(fact_list, { _("CONTENT"), self:getNSFW(manga) })
  end
  local updated_ts = manga.last_updated and parse_iso8601(manga.last_updated)
  if updated_ts then
    table.insert(fact_list, { _("UPDATED"), timeAgo(updated_ts) })
  end
  local gap = Style.GAP
  local box_w = math.floor((inner_w - 2 * gap) / 3)
  local facts = HorizontalGroup:new { align = "top", HorizontalSpan:new { width = margin } }
  for i, fact in ipairs(fact_list) do
    if i > 1 then
      table.insert(facts, HorizontalSpan:new { width = gap })
    end
    table.insert(facts, factBox(fact[1], fact[2], box_w))
  end
  -- The row and the space under it, or nothing when no fact is known.
  local facts_block = VerticalGroup:new { align = "left" }
  if #fact_list > 0 then
    table.insert(facts_block, facts)
    table.insert(facts_block, Style.vspace(px(26)))
  end

  local top = VerticalGroup:new {
    align = "left",
    bar,
    Style.vspace(px(26)),
    header,
    Style.vspace(px(26)),
    facts_block,
    HorizontalGroup:new {
      HorizontalSpan:new { width = margin },
      VerticalGroup:new {
        align = "left",
        Style.text { text = _("DESCRIPTION"), size = 24, bold = true },
        Style.vspace(px(8)),
        Style.rule(inner_w, Style.RULE),
        Style.vspace(px(14)),
      },
    },
  }

  -- The description takes the rest of the screen and scrolls.
  local desc_h = math.max(px(160), height - top:getSize().h - px(30))
  self.input_note = ScrollTextWidget:new {
    text = plainDescription(manga.description) or _("No description."),
    face = Style.face(26),
    width = inner_w,
    height = desc_h,
    -- The widget refreshed when the text scrolls: this screen. A TextViewer
    -- built here would render a hidden full-screen bitmap on every open.
    dialog = self,
    scroll = true,
    focused = false,
    parent = self,
  }
  table.insert(self.layout, { self.input_note })

  table.insert(top, HorizontalGroup:new { HorizontalSpan:new { width = margin }, self.input_note })
  -- `top` was measured above, which fixed its layout without the
  -- description; lay it out again or drawing it crashes.
  top:resetLayout()
  return top
end

--- @param manga MManga
function MangaInfoWidget:getStatus(manga)
  if manga.status == PublishingStatus.Ongoing then
    return _("Ongoing")
  elseif manga.status == PublishingStatus.Completed then
    return _("Completed")
  elseif manga.status == PublishingStatus.Cancelled then
    return _("Cancelled")
  elseif manga.status == PublishingStatus.Hiatus then
    return _("Hiatus")
  elseif manga.status == PublishingStatus.NotPublished then
    return _("Not published")
  end
  return _("Unknown")
end

--- @param manga MManga
function MangaInfoWidget:getNSFW(manga)
  if manga.nsfw == MangaContentRating.Safe then
    return _("Safe")
  elseif manga.nsfw == MangaContentRating.Suggestive then
    return _("Suggestive")
  elseif manga.nsfw == MangaContentRating.Nsfw then
    return _("NSFW")
  end

  return "N/A"
end

function MangaInfoWidget:onSwipe(__, ges_ev)
  local direction = require("ui/bidi").flipDirectionIfMirroredUILayout(ges_ev.direction)
  if direction == "south" or direction == "east" then
    -- Swipe down, or right like the ‹ back arrow, to go back.
    return self:onClose()
  elseif direction == "west" or direction == "north" then
    UIManager:show(TextViewer:new {
      title = _("Description"),
      text = plainDescription(self.manga.description) or _("No description."),
    })
    return true
  else     -- diagonal swipe
    -- trigger full refresh
    UIManager:setDirty(nil, "full", nil, true)
    -- a long diagonal swipe may also be used for taking a screenshot,
    -- so let it propagate
    return false
  end
end

function MangaInfoWidget:onMultiSwipe(__, _)
  -- For consistency with other fullscreen widgets where swipe south can't be
  -- used to close and where we then allow any multiswipe to close, allow any
  -- multiswipe to close this widget too.
  self:onClose()
  return true
end

function MangaInfoWidget:onClose(run_return_callback)
  -- NOTE: Flash on close to avoid ghosting, since we show an image.
  UIManager:close(self, "flashpartial")
  if self.close_callback then
    self.close_callback()
  end
  if self.on_return_callback and run_return_callback ~= false then
    self.on_return_callback()
  end
  return true
end

--- @param source_id string
--- @param manga_id string
--- @return SuccessfulResponse<[MManga, number]>|ErrorResponse|nil
function MangaInfoWidget:refreshDetails(source_id, manga_id)
  if not NetworkMgr:isConnected() then
    local cancel_id = Backend.createCancelId()
    local response = Backend.cachedMangaDetails(cancel_id, source_id, manga_id)

    if response.type == 'ERROR' then
      ErrorDialog:show(response.message)

      return
    end

    return { type = 'SUCCESS', body = response.body }
  end

  local cancel_id_1 = Backend.createCancelId()
  local cancel_id_2 = Backend.createCancelId()

  local responses, cancelled = LoadingDialog:showAndRun(
    _("Refreshing details..."),
    function()
      local a1 = Backend.refreshMangaDetails(cancel_id_1, source_id, manga_id)
      local a2 = Backend.cachedMangaDetails(cancel_id_2, source_id, manga_id)

      return { a1, a2 }
    end,
    function()
      Backend.cancel(cancel_id_1)
      Backend.cancel(cancel_id_2)

      local cancelledMessage = InfoMessage:new {
        text = _("Refresh details cancelled."),
      }
      UIManager:show(cancelledMessage)
    end
  )

  if cancelled then
    return
  end

  if responses[1].type == 'ERROR' then
    ErrorDialog:show(responses[1].message)

    return
  end
  if responses[2].type == 'ERROR' then
    ErrorDialog:show(responses[2].message)

    return
  end

  return responses[2]
end

--- @param raw_manga Manga
--- @param on_return_callback fun()|nil
--- @param from_chapter_list boolean|nil opened from the manga's chapter list
--- @return boolean shown false when the details could not be fetched or the
--- user cancelled: the caller should then stay open.
function MangaInfoWidget:fetchAndShow(raw_manga, on_return_callback, from_chapter_list)
  local response = self:refreshDetails(raw_manga.source.id, raw_manga.id)
  if response == nil then
    return false
  end

  ---@diagnostic disable-next-line: redundant-parameter
  local widget = MangaInfoWidget:new {
    raw_manga = raw_manga,
    manga = response.body[1],
    per_read = response.body[2],
    on_return_callback = on_return_callback,
    from_chapter_list = from_chapter_list,
  }
  UIManager:show(widget)
  return true
end

return MangaInfoWidget
