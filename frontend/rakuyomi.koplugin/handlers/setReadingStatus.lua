local StatusPickerDialog = require("StatusPickerDialog")

--- @param manga Manga
--- @param on_done fun(status)|nil called after the status was saved
local function setReadingStatus(manga, on_done)
  StatusPickerDialog:fetchAndShow(manga, on_done)
end

return setReadingStatus
