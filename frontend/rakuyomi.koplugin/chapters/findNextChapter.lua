local compareChapterNumbers = require("chapters/compareChapterNumbers")

--- Finds the index of the given chapter on the chapter listing.
---
--- @param haystack Chapter[] The chapter listing.
--- @param needle Chapter The chapter being looked for.
--- @return number|nil The index of the chapter on the listing, or nil, if it could not be found.
--- @private
local function findChapterIndex(haystack, needle)
  local function isSameChapter(a, b)
    return a.source_id == b.source_id and a.manga_id == b.manga_id and a.id == b.id
  end

  for i, chapter in ipairs(haystack) do
    if isSameChapter(chapter, needle) then
      return i
    end
  end

  return nil
end

--- Attempts to find the next chapter from the given chapter, comparing by
--- volume and chapter number (see compareChapterNumbers).
--- If multiple candidates are found, we'll attempt to pick a chapter belonging to
--- the same scanlation group.
--- If no candidate is found, the publish date is used, then the position in the
--- chapter list.
---
--- @param chapters Chapter[] The list of chapters of the manga.
--- @param current_chapter Chapter The current chapter.
--- @param is_desc boolean? Whether the chapter list is sorted newest first
--- (descending). Defaults to `true`, keeping the historical assumption that
--- the chapter list is ordered newest first.
--- @return Chapter|nil chapter The next chapter, if found, or nil.
local function findNextChapter(chapters, current_chapter, is_desc)
  -- Two separate searches, so their candidates are never compared with each
  -- other: a match by chapter number, and, for chapters without numbers, a
  -- match by publish date. Comparing a numbered candidate with a dated one
  -- compared a number with nil and crashed KOReader.
  local by_number = nil
  local by_date = nil

  for __, candidate in ipairs(chapters) do
    if candidate.chapter_num ~= nil and current_chapter.chapter_num ~= nil then
      if compareChapterNumbers(candidate, current_chapter) > 0 then
        local closer = by_number and compareChapterNumbers(candidate, by_number)
        if by_number == nil or closer < 0 then
          by_number = candidate
        elseif closer == 0
            and current_chapter.scanlator ~= nil
            and candidate.scanlator == current_chapter.scanlator then
          -- Same number: prefer the same scanlation group.
          by_number = candidate
        end
      end
    elseif candidate.last_updated ~= nil and current_chapter.last_updated ~= nil
        and candidate.last_updated > current_chapter.last_updated then
      -- A chapter number is unknown: the closest chapter published after.
      if by_date == nil or candidate.last_updated < by_date.last_updated then
        by_date = candidate
      end
    end
  end

  if by_number ~= nil then
    return by_number
  end
  if by_date ~= nil then
    return by_date
  end

  -- Fallback to the position in the chapter list. With descending order the
  -- next chapter sits right before the current one; with ascending order it
  -- sits right after it.
  local index = findChapterIndex(chapters, current_chapter)
  if index == nil then
    -- The chapter is not in this list (a filter hides it): no next chapter,
    -- rather than crashing KOReader.
    return nil
  end

  if is_desc == false then
    if index < #chapters then
      return chapters[index + 1]
    end
  elseif index > 1 then
    return chapters[index - 1]
  end

  -- Everything failed. We have no next chapter 🤷.
  return nil
end

return findNextChapter
