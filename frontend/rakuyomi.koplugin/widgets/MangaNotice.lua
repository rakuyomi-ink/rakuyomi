local InfoMessage = require("ui/widget/infomessage")

local Style = require("widgets/MangaStyle")

--- Rakuyomi's notices ("Added to library.", "Downloading chapter...") in the
--- manga look: no ⓘ icon, square corners, a thick black frame with a hard
--- shadow. Everything else is KOReader's InfoMessage: tap to dismiss,
--- timeouts, show delays, shrinking long text.
---
--- Only rakuyomi uses it; KOReader's own messages and its sleep screen keep
--- their usual look.
local MangaNotice = InfoMessage:extend {
  show_icon = false,
  face = Style.face(26),
}

function MangaNotice:init()
  InfoMessage.init(self)
  Style.stylePopup(self)
end

return MangaNotice
