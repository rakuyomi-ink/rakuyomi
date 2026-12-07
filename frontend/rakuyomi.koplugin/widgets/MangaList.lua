local BD = require("ui/bidi")
local CenterContainer = require("ui/widget/container/centercontainer")
local Device = require("device")
local FrameContainer = require("ui/widget/container/framecontainer")
local Geom = require("ui/geometry")
local GestureRange = require("ui/gesturerange")
local HorizontalGroup = require("ui/widget/horizontalgroup")
local HorizontalSpan = require("ui/widget/horizontalspan")
local InputContainer = require("ui/widget/container/inputcontainer")
local LeftContainer = require("ui/widget/container/leftcontainer")
local NetworkMgr = require("ui/network/manager")
local TextBoxWidget = require("ui/widget/textboxwidget")
local UIManager = require("ui/uimanager")
local VerticalGroup = require("ui/widget/verticalgroup")
local Screen = Device.screen

local Style = require("widgets/MangaStyle")
local keepAboveHomescreen = require("utils/keepAboveHomescreen")

local px = Style.px

--- The list screen of the redesign, shared by the chapter list, search
--- results and notifications: a title bar, an optional header, rows a page
--- at a time, and a pager.
---
--- It takes the place of KOReader's Menu for those screens and keeps the
--- parts of its interface they use, so their logic is unchanged:
---   item_table      the rows; each may set title, sub, tag, tag_dark,
---                   cover, cover_title, dim, or Menu's text, post_text,
---                   mandatory; select_enabled = false makes it a message
---   updateItems()   draws the rows again
---   onMenuSelect / onMenuHold / onPrimaryMenuChoice / onContextMenuChoice
---   onSwipe, switchItemTable(nil, nil, n), onClose, onReturn, page
---
--- A screen fills in barLabel(), barButtons() and, if it wants one,
--- buildHeader(width); it can also replace buildRow(item, width).
local MangaList = InputContainer:extend {
  name = "rakuyomi_list",
  covers_fullscreen = true,
  title = "",
  item_table = nil,
  page = 1,
  --- Height of one row; screens with covers use the taller default.
  row_height = px(140),
}

-- Rows with a cover.
local COVER_W = px(78)
local COVER_H = px(112)

function MangaList:init()
  self:setSize()
  self.show_parent = self
  self.item_table = self.item_table or {}
  self.page = self.page or 1
  if Device:hasKeys() then
    self.key_events = { Back = { { Device.input.group.Back } } }
  end
  self.ges_events = {
    Swipe = { GestureRange:new { ges = "swipe", range = function() return self.dimen end } },
  }
  self:registerTopZone()
end

--- Takes the screen's current size.
function MangaList:setSize()
  self.width = Screen:getWidth()
  self.height = Screen:getHeight()
  self.dimen = Geom:new { x = 0, y = 0, w = self.width, h = self.height }
end

--- A swipe down from the very top opens KOReader's menu, as on the screens
--- this replaces. Only the swipe: a tap there is for the buttons. Zones are
--- measured in pixels when registered, so this is done again on rotation.
function MangaList:registerTopZone()
  self:registerTouchZones({ {
    id = "rakuyomi_top_swipe",
    ges = "swipe",
    screen_zone = { ratio_x = 0, ratio_y = 0, ratio_w = 1, ratio_h = 0.05 },
    handler = function(ges)
      if ges.direction ~= "south" then
        return false
      end
      local FileManager = require("apps/filemanager/filemanager")
      if FileManager.instance and FileManager.instance.menu then
        FileManager.instance.menu:onShowMenu()
        return true
      end
      return false
    end,
  } })
end

-- ---------------------------------------------------------------------------
-- What a screen fills in
-- ---------------------------------------------------------------------------

function MangaList:barLabel()
  return self.title or ""
end

--- Buttons for the right of the title bar.
function MangaList:barButtons()
  return {}
end

--- A section between the title bar and the rows, or nil.
function MangaList:buildHeader(_width)
  return nil
end

-- ---------------------------------------------------------------------------
-- Menu's interface
-- ---------------------------------------------------------------------------

function MangaList:updateItems()
  self:draw()
end

function MangaList:onMenuSelect(item)
  if item.select_enabled == false then
    return true
  end
  self:onPrimaryMenuChoice(item)
  return true
end

function MangaList:onMenuHold(item)
  if item.select_enabled == false then
    return true
  end
  self:onContextMenuChoice(item)
  return true
end

function MangaList:onPrimaryMenuChoice(item)
  if item.callback then
    item.callback()
  end
end

function MangaList:onContextMenuChoice(_item)
end

--- Shows the page that holds row `itemnumber`.
function MangaList:switchItemTable(_title, _items, itemnumber)
  self.itemnumber = itemnumber
  self:draw()
end

function MangaList:onClose()
  UIManager:close(self)
  return true
end

--- The back arrow and the Back key: the screen's own way back.
function MangaList:goBack()
  if self.onReturn then
    self:onReturn()
  else
    self:onClose()
  end
end

function MangaList:onBack()
  self:goBack()
  return true
end

--- Lays the screen out again for a new screen size.
function MangaList:relayout()
  self:setSize()
  self:registerTopZone()
  self:draw()
end

function MangaList:onScreenResize()
  self:relayout()
  return false
end

--- A rotation asked for while this screen is on top: KOReader's file
--- manager below never gets it, so it is passed on here.
function MangaList:onSetRotationMode(mode)
  if Style.rotate(mode) then
    self:relayout()
    UIManager:setDirty("all", "full")
  end
  return true
end

--- Swipe left for the next page, right for the previous one (mirrored in
--- right-to-left languages).
function MangaList:onSwipe(_arg, ges)
  local direction = BD.flipDirectionIfMirroredUILayout(ges.direction)
  if direction == "west" then
    self:turnPage(1)
    return true
  elseif direction == "east" then
    self:turnPage(-1)
    return true
  end
end

function MangaList:onNetworkConnected()
  self:draw()
end

function MangaList:onNetworkDisconnected()
  self:draw()
end

function MangaList:turnPage(delta)
  self:goToPage(self.page + delta)
end

function MangaList:goToPage(target)
  if not self.page_count or target < 1 or target > self.page_count or target == self.page then
    return
  end
  self.page = target
  self:draw()
end

-- ---------------------------------------------------------------------------
-- Drawing
-- ---------------------------------------------------------------------------

--- A row: an optional cover, a bold title, a grey line under it, and a tag
--- on the right, or `right`, a widget such as a button, in its place.
function MangaList:buildRow(item, inner_w, right)
  local row_h = self.row_height
  local tag = right
  if not tag and item.tag then
    tag = Style.tag(item.tag, not item.tag_dark and not item.tag_soft, item.tag_soft)
  elseif not tag and item.title == nil and item.mandatory and item.mandatory ~= "" then
    -- Only rows made for the old Menu, which have no title of their own.
    tag = Style.text { text = item.mandatory, size = 22, color = Style.SUBTLE, max_width = px(260) }
  end
  local tag_w = tag and (tag:getSize().w + px(22)) or 0

  local cover_w = 0
  local content = HorizontalGroup:new { align = "center" }
  if item.cover ~= nil or item.show_cover then
    table.insert(content, Style.cover(item.cover, item.cover_title or item.title or item.text, COVER_W, COVER_H))
    table.insert(content, HorizontalSpan:new { width = px(27) })
    cover_w = COVER_W + px(27)
  end
  local text_w = inner_w - cover_w - tag_w

  local lines = VerticalGroup:new {
    align = "left",
    Style.text {
      text = item.title or item.text or "",
      size = 30,
      bold = true,
      color = item.dim and Style.SUBTLE or Style.INK,
      max_width = text_w,
    },
  }
  local sub = item.sub
  if sub == nil and item.title == nil then
    sub = item.post_text
  end
  if sub and sub ~= "" then
    table.insert(lines, Style.vspace(px(6)))
    table.insert(lines, Style.text { text = sub, size = 22, color = Style.SUBTLE, max_width = text_w })
  end
  table.insert(content, lines)

  local line = HorizontalGroup:new {
    align = "center",
    LeftContainer:new { dimen = Geom:new { w = inner_w - tag_w, h = row_h - Style.RULE }, content },
  }
  if tag then
    table.insert(line, HorizontalSpan:new { width = px(22) })
    table.insert(line, tag)
  end
  return VerticalGroup:new { align = "left", line, Style.rule(inner_w) }
end

--- A centred message in place of the rows.
function MangaList:buildMessage(text, inner_w, height)
  return CenterContainer:new {
    dimen = Geom:new { w = inner_w, h = height },
    TextBoxWidget:new {
      text = text,
      face = Style.face(26),
      width = inner_w - px(40),
      alignment = "center",
    },
  }
end

--- @param quiet boolean|nil rebuild without refreshing the display (the
--- clock refreshes only its own strip)
function MangaList:draw(quiet)
  local width, height = self.width, self.height
  local inner_w = width - 2 * Style.MARGIN

  local buttons = self:barButtons()
  if not NetworkMgr:isConnected() then
    table.insert(buttons, 1, Style.tag("OFFLINE", true))
  end
  local bar = Style.titleBar {
    width = width,
    label = self:barLabel(),
    on_back = function() self:goBack() end,
    buttons = buttons,
  }
  local header = self:buildHeader(width)

  local items = self.item_table or {}
  self.page_count = self.page_count or 1
  local pager_h = Style.pager {
    width = width, page = 1, page_count = 1, on_go = function() end,
  }:getSize().h

  local used = bar:getSize().h + (header and header:getSize().h or 0) + pager_h + px(14)
  local rows_h = math.max(self.row_height, height - used)
  local per_page = math.max(1, math.floor(rows_h / self.row_height))
  self.per_page = per_page

  local message = (#items == 1 and items[1].select_enabled == false) and (items[1].title or items[1].text) or nil
  local count = message and 1 or #items
  self.page_count = math.max(1, math.ceil(count / per_page))
  if self.itemnumber then
    self.page = math.ceil(self.itemnumber / per_page)
    self.itemnumber = nil
  end
  self.page = math.min(math.max(1, self.page or 1), self.page_count)

  local list = VerticalGroup:new { align = "left" }
  if message or #items == 0 then
    table.insert(list, self:buildMessage(message or "", inner_w, rows_h))
  else
    local first = (self.page - 1) * per_page + 1
    for i = first, math.min(#items, first + per_page - 1) do
      local item = items[i]
      table.insert(list, Style.tappable(
        self:buildRow(item, inner_w),
        function() self:onMenuSelect(item) end,
        function() self:onMenuHold(item) end
      ))
    end
  end
  -- Fill the rest so the pager stays at the bottom. The group lays itself
  -- out when first measured, so it must lay out again after this.
  local list_h = list:getSize().h
  if list_h < rows_h then
    table.insert(list, Style.vspace(rows_h - list_h))
    list:resetLayout()
  end

  local screen = VerticalGroup:new { align = "left", bar }
  if header then
    table.insert(screen, header)
  end
  table.insert(screen, Style.vspace(px(14)))
  table.insert(screen, HorizontalGroup:new { HorizontalSpan:new { width = Style.MARGIN }, list })
  table.insert(screen, Style.pager {
    width = width,
    page = self.page,
    page_count = self.page_count,
    on_go = function(page) self:goToPage(page) end,
  })

  -- Free the previous drawing now rather than when Lua gets round to it:
  -- page turns would otherwise pile up text and image buffers.
  if self[1] and self[1].free then
    self[1]:free()
  end
  self[1] = FrameContainer:new {
    bordersize = 0,
    padding = 0,
    margin = 0,
    background = Style.PAPER,
    width = width,
    height = height,
    screen,
  }
  -- A closed screen (the chapter list while a chapter is open) is drawn
  -- again for later, but must not refresh the display over the reader.
  if not quiet and UIManager:isWidgetShown(self) then
    UIManager:setDirty(self, function() return "ui", self.dimen end)
  end
end

--- Draws first if the screen never did (when its list failed to load).
function MangaList:paintTo(bb, x, y)
  if self[1] == nil then
    self:draw()
  end
  InputContainer.paintTo(self, bb, x, y)
end

--- Frees what the screen drew once it closes, then collects garbage a
--- moment later, as KOReader's own cover browser does: decoded images live
--- outside Lua, so Lua's collector does not see the memory they hold.
function MangaList:onCloseWidget()
  if self[1] and self[1].free then
    self[1]:free()
  end
  -- Forget it too, so showing the screen again draws it anew instead of
  -- painting freed buffers.
  self[1] = nil
  Style.stopClock(self)
  UIManager:scheduleIn(0.2, function()
    collectgarbage()
    collectgarbage()
  end)
end

function MangaList:onShow()
  UIManager:setDirty(self, function() return "ui", self.dimen end)
  keepAboveHomescreen(self)
  Style.startClock(self, function() self:draw(true) end)
end

return MangaList
