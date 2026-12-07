local ConfirmBox = require("ui/widget/confirmbox")

local Style = require("widgets/MangaStyle")

--- Rakuyomi's yes/no questions ("Remove from library?") in the manga look:
--- no ? icon, square corners, a thick black frame with a hard shadow.
--- Everything else is KOReader's ConfirmBox.
local MangaConfirm = ConfirmBox:extend {
  face = Style.face(26),
}

function MangaConfirm:init()
  ConfirmBox.init(self)
  -- ConfirmBox always puts an icon and a gap before the text, in the first
  -- row of its frame. KOReader can redo init() (to shrink long text), so
  -- only remove them while the icon is still there.
  local frame = self.movable and self.movable[1]
  local column = frame and frame[1]
  local content = column and column[1]
  if content and content[1] and content[1].icon then
    table.remove(content, 1) -- icon
    table.remove(content, 1) -- gap
    content:resetLayout()
  end
  Style.stylePopup(self)
end

return MangaConfirm
