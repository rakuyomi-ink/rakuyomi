--- Compares the story position of two chapters by their numbers.
---
--- When both chapters carry a volume number and the volumes differ, the
--- volume decides, so series whose chapter numbers restart every volume
--- (Vol.2 Ch.1 after Vol.1 Ch.10) are walked in order. Otherwise the chapter
--- number decides: many sources leave the volume of the newest chapters
--- empty, while their numbers keep counting up.
---
--- @param a Chapter
--- @param b Chapter
--- @return number|nil order -1 when `a` comes before `b`, 1 when after, 0
--- when they share a position (e.g. two scanlation groups), or nil when
--- either chapter has no number.
local function compareChapterNumbers(a, b)
  if a.chapter_num == nil or b.chapter_num == nil then
    return nil
  end
  if a.volume_num ~= nil and b.volume_num ~= nil and a.volume_num ~= b.volume_num then
    return a.volume_num < b.volume_num and -1 or 1
  end
  if a.chapter_num == b.chapter_num then
    return 0
  end
  return a.chapter_num < b.chapter_num and -1 or 1
end

return compareChapterNumbers
