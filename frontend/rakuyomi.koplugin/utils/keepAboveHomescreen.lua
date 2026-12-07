local UIManager = require("ui/uimanager")
local logger = require("logger")

--- Keeps a rakuyomi screen above another plugin's home screen.
---
--- SimpleUI hides its home screen while a book is open and puts it back on
--- top of the window stack a moment after the book closes, which is after
--- rakuyomi has already shown its own screen. Nothing redraws the whole
--- display then, so rakuyomi stays visible, but once a minute the home
--- screen redraws its clock, Wi-Fi and battery, and those boxes appear over
--- rakuyomi.
---
--- Shortly after `widget` is shown, this moves any home screen that sits
--- above it to just below it. Only home screens move: dialogs and messages
--- above rakuyomi stay where they are.
---
--- @param widget table a full-screen rakuyomi widget that was just shown
local function check(widget)
  local stack = UIManager._window_stack
  if type(stack) ~= "table" then
    return
  end
  local own_index
  for i, entry in ipairs(stack) do
    if entry.widget == widget then
      own_index = i
      break
    end
  end
  if not own_index then
    return -- already closed
  end
  local moved = false
  local i = own_index + 1
  while i <= #stack do
    local other = stack[i].widget
    if other and other.name == "homescreen" then
      table.insert(stack, own_index, table.remove(stack, i))
      own_index = own_index + 1
      moved = true
    end
    i = i + 1
  end
  if moved then
    logger.info("rakuyomi: moved a home screen back below", widget.name)
    UIManager:setDirty(widget, "ui")
  end
  -- For diagnosis: anything else still drawn above this screen.
  local above = {}
  for j = own_index + 1, #stack do
    local other = stack[j].widget
    table.insert(above, tostring(other and (other.name or other.id) or "?")
      .. (other and other.covers_fullscreen and "(full)" or ""))
  end
  if #above > 0 then
    logger.info("rakuyomi: windows above", widget.name, ":", table.concat(above, ", "))
  end
end

return function(widget)
  -- Twice: SimpleUI usually acts within a moment, but on a slow Kindle, or
  -- after a long chapter load, it can come later.
  UIManager:scheduleIn(0.5, function() check(widget) end)
  UIManager:scheduleIn(2, function() check(widget) end)
end
