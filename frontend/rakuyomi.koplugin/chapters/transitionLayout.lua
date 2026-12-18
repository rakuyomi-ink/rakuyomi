--- Where the buttons of the chapter transition bar go.
---
--- The bar shows at either end of a chapter:
---   end of chapter:   [ CHAPTERS ] [ NEXT CHAPTER › ]
---   start of chapter: [ ‹ PREVIOUS CHAPTER ] [ CHAPTERS ]
--- The main button (next or previous chapter) always sits on the side of
--- the screen whose taps go that way, so a tap that turned the pages keeps
--- going the same way. KOReader mirrors its page-turn tap zones when pages
--- turn right to left (manga), and again in right-to-left UI languages, so
--- this does the same. Sides are physical: the caller draws them without
--- mirroring.
local transitionLayout = {}

--- @alias TransitionAction "next"|"finish"|"previous"|"home"|"chapters"

--- @class TransitionLayout
--- @field left TransitionAction
--- @field right TransitionAction
--- @field primary TransitionAction the dark, main button

--- Whether forward page-turn taps are on the left half of the screen.
--- This follows KOReader's left/right tap zones (the default). With its
--- top/bottom tap zones, forward and back are not left and right: the bar
--- then still puts the main button where it would be with left/right zones.
--- @param rtl boolean pages turn right to left
--- @param mirrored_ui boolean the UI language is written right to left
--- @return boolean
function transitionLayout.forwardOnLeft(rtl, mirrored_ui)
  return (rtl and true or false) ~= (mirrored_ui and true or false)
end

--- @param kind "end"|"start" which end of the chapter the bar is at
--- @param has_target boolean whether there is a next (end) or previous (start) chapter
--- @param rtl boolean pages turn right to left
--- @param mirrored_ui boolean the UI language is written right to left
--- @return TransitionLayout
function transitionLayout.compute(kind, has_target, rtl, mirrored_ui)
  local forward_on_left = transitionLayout.forwardOnLeft(rtl, mirrored_ui)
  local primary, primary_on_left
  if kind == "end" then
    -- No next chapter: FINISH still marks the chapter read and leaves.
    primary = has_target and "next" or "finish"
    primary_on_left = forward_on_left
  else
    -- No previous chapter: nothing to go back to, so offer HOME instead.
    primary = has_target and "previous" or "home"
    primary_on_left = not forward_on_left
  end
  if primary_on_left then
    return { left = primary, right = "chapters", primary = primary }
  end
  return { left = "chapters", right = primary, primary = primary }
end

--- The action under a tap at `x`, or nil for a tap in the gap between the
--- buttons (so a tap that misses both does nothing).
--- @param layout TransitionLayout
--- @param x number tap position
--- @param width number screen width
--- @param dead_band number half-width of the ignored strip around the middle
--- @return TransitionAction|nil
function transitionLayout.actionAt(layout, x, width, dead_band)
  local middle = width / 2
  if math.abs(x - middle) <= (dead_band or 0) then
    return nil
  end
  if x < middle then
    return layout.left
  end
  return layout.right
end

return transitionLayout
