--- Where a continuous-mode (scroll, webtoon) view is, from KOReader's
--- `view.page_states`: one state per page on screen, each with the part of
--- the page shown (`visible_area`) and the page itself (`page_area`). The
--- page area does not start at 0 when the page is cropped to its content.
local scrollEnds = {}

local SLACK = 1

--- Whether the top of the first page is on screen.
--- @param page_states table[]|nil
--- @return boolean
function scrollEnds.atStart(page_states)
  local first = page_states and page_states[1]
  if not (first and first.page == 1 and first.visible_area) then
    return false
  end
  local top = first.page_area and first.page_area.y or 0
  return first.visible_area.y <= top + SLACK
end

--- Whether the bottom of the last page is on screen.
--- @param page_states table[]|nil
--- @param total number|nil the chapter's page count
--- @return boolean
function scrollEnds.atEnd(page_states, total)
  local last = page_states and page_states[#page_states]
  if not (last and total and last.page == total and last.visible_area and last.page_area) then
    return false
  end
  return last.visible_area.y + last.visible_area.h >= last.page_area.y + last.page_area.h - SLACK
end

return scrollEnds
