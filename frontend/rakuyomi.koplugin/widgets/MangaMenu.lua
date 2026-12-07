local ButtonDialog = require("ui/widget/buttondialog")

local Style = require("widgets/MangaStyle")

--- Rakuyomi's button menus (☰, long-press menus, sort and filter choices)
--- in the manga look: square corners, a thick black frame and a hard
--- shadow. Everything else is KOReader's ButtonDialog.
local MangaMenu = ButtonDialog:extend {}

function MangaMenu:init()
  ButtonDialog.init(self)
  Style.stylePopup(self)
end

return MangaMenu
