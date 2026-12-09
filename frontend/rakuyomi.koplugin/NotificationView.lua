local Trapper = require("ui/trapper")

local Backend = require("Backend")
local ErrorDialog = require("ErrorDialog")
local MangaList = require("widgets/MangaList")
local Style = require("widgets/MangaStyle")

local ConfirmBox = require("widgets/MangaConfirm")
local UIManager = require("ui/uimanager")
local _ = require("gettext+")
local ChapterListing = require("ChapterListing")
local InfoMessage = require("widgets/MangaNotice")



--- @class Menu
--- @field new fun(self: Menu): Menu

--- @class NotificationView : Menu
--- @field notifications Notification[]
--- @field title_bar any
--- @field is_borderless boolean
--- @field no_title boolean
--- @field page_info any
--- @field path_items any
--- @field path any
--- @field focused_path any
--- @field inner_dimen any
--- @field on_return_callback fun()|nil
local NotificationView = MangaList:extend {
  name = "notification_view",
  is_enable_shortcut = false,
  is_popout = false,
  title = _("Notifications"),

  notifications = nil,
  on_return_callback = nil
}

function NotificationView:init()
  self.mangas = self.mangas or {}
  self.notifications = self.notifications or {}
  local page = self.page
  MangaList.init(self)
  self.page = page
  self:updateItems()
end

function NotificationView:clearAll()
  local response = Backend.clearNotifications()
  if response.type == 'ERROR' then
    ErrorDialog:show(response.message)
    return
  end
  UIManager:show(InfoMessage:new {
    text = _("Cleared all notifications!")
  })
  self.notifications = {}
  self:updateItems()
end

function NotificationView:barButtons()
  if #self.notifications == 0 then
    return {}
  end
  return {
    Style.textButton {
      text = _("CLEAR ALL"),
      width = Style.px(200),
      height = Style.BUTTON,
      size = 22,
      on_tap = function()
        UIManager:show(ConfirmBox:new {
          text = _("Clear all notifications?"),
          ok_text = _("Clear all"),
          ok_callback = function() self:clearAll() end,
        })
      end,
    },
  }
end

function NotificationView:updateItems()
  if #self.notifications > 0 then
    local item_table = {}
    for __, notify in ipairs(self.notifications) do
      local chapter = _("Ch.") .. " " .. (notify.chapter_number or "?")
      if notify.chapter_title and notify.chapter_title ~= "" then
        chapter = chapter .. " \u{00B7} " .. notify.chapter_title
      end
      table.insert(item_table, {
        notify = notify,
        text = notify.manga_title,
        title = notify.manga_title,
        sub = chapter,
        tag = _("NEW"),
        tag_dark = true,
        cover = notify.manga_cover,
        show_cover = true,
      })
    end
    self.item_table = item_table
  else
    self.item_table = self:generateEmptyViewItemTable()
  end
  MangaList.updateItems(self)
end

--- @private
function NotificationView:generateEmptyViewItemTable()
  return {
    {
      text = _("No new chapters.") .. "\n" .. _("New chapters of manga in your library show up here."),
      dim = true,
      select_enabled = false,
    }
  }
end

--- @param onReturnCallback fun()
--- @return boolean shown false when the notifications could not be fetched:
--- the caller should then stay open.
function NotificationView:fetchAndShow(onReturnCallback)
  local response = Backend.getNotifications()
  if response.type == 'ERROR' then
    ErrorDialog:show(response.message)

    return false
  end

  local notifications = response.body

  ---@diagnostic disable-next-line: redundant-parameter
  local widget = NotificationView:new {
    notifications = notifications,
    covers_fullscreen = true, -- hint for UIManager:_repaint()
    page = self.page,
    on_return_callback = onReturnCallback
  }
  ---@diagnostic disable-next-line: inject-field
  widget.on_return_callback = onReturnCallback
  UIManager:show(widget)
  return true
end

--- @private
function NotificationView:onMenuSelect(item)
  local onReturnCallback = function()
    self:fetchAndShow(self.on_return_callback)
  end

  Trapper:wrap(function()
    --- @type Notification
    local notify = item.notify
    local manga = {
      id = notify.chapter_id.manga_id.manga_id,
      source = {
        id = notify.chapter_id.manga_id.source_id
      },
      title = notify.manga_title
    }

    if ChapterListing:fetchAndShow(manga, onReturnCallback, true) then
      self:onClose(false)
    end
  end)
end

function NotificationView:onMenuHold(item)
  local confirm_dialog
  confirm_dialog = ConfirmBox:new {
    text = _("Delete this notification?"),
    ok_text = _("Delete"),
    cancel_text = _("Cancel"),
    ok_callback = function()
      UIManager:close(confirm_dialog)

      local response = Backend.removeNotification(item.notify.id)
      if response.type == 'ERROR' then
        ErrorDialog:show(response.message)

        return
      end

      local response_n = Backend.getNotifications()
      if response_n.type == 'ERROR' then
        ErrorDialog:show(response_n.message)

        return
      end

      self.notifications = response_n.body
      self:updateItems()
    end,
    cancel_callback = function()
      UIManager:close(confirm_dialog)
    end
  }

  UIManager:show(confirm_dialog)
  return true
end

function NotificationView:onClose(call_return)
  UIManager:close(self)
  if self.on_return_callback and call_return ~= false then
    self.on_return_callback()
  end
end

return NotificationView
