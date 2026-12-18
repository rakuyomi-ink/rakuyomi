local compareChapterNumbers = require("chapters/compareChapterNumbers")

--- Finds the previous chapter (earlier in story) from the given chapter.
--- This mirrors findNextChapter but in the opposite direction.
---
--- @param chapters Chapter[] The list of chapters of the manga.
--- @param current_chapter Chapter The current chapter.
--- @param is_desc boolean? Whether the chapter list is sorted newest first
--- (descending). Defaults to `true`, keeping the historical assumption that
--- the chapter list is ordered newest first.
--- @return Chapter|nil chapter The previous chapter, if found, or nil.
local function findPreviousChapter(chapters, current_chapter, is_desc)
  -- Two separate searches, as in findNextChapter, so a numbered candidate
  -- is never compared with a dated one (that compared a number with nil and
  -- crashed KOReader).
  local by_number = nil
  local by_date = nil

  for __, candidate in ipairs(chapters) do
    if candidate.chapter_num ~= nil and current_chapter.chapter_num ~= nil then
      if compareChapterNumbers(candidate, current_chapter) < 0 then
        local closer = by_number and compareChapterNumbers(candidate, by_number)
        if by_number == nil or closer > 0 then
          by_number = candidate
        elseif closer == 0
            and current_chapter.scanlator ~= nil
            and candidate.scanlator == current_chapter.scanlator then
          -- Same number: prefer the same scanlation group.
          by_number = candidate
        end
      end
    elseif candidate.last_updated ~= nil and current_chapter.last_updated ~= nil
        and candidate.last_updated < current_chapter.last_updated then
      -- A chapter number is unknown: the closest chapter published before.
      if by_date == nil or candidate.last_updated > by_date.last_updated then
        by_date = candidate
      end
    end
  end

  local best_candidate = by_number or by_date

  if best_candidate ~= nil then
    return best_candidate
  end

  -- Fallback to the position in the chapter list. With descending order the
  -- previous chapter sits right after the current one; with ascending order
  -- it sits right before it.
  local function isSameChapter(a, b)
    return a.source_id == b.source_id and a.manga_id == b.manga_id and a.id == b.id
  end

  local index = nil
  for i, chapter in ipairs(chapters) do
    if isSameChapter(chapter, current_chapter) then
      index = i
      break
    end
  end

  if index ~= nil then
    if is_desc == false then
      if index > 1 then
        return chapters[index - 1]
      end
    elseif index < #chapters then
      return chapters[index + 1]
    end
  end

  return nil
end

return findPreviousChapter
