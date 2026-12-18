---@diagnostic disable: undefined-global, undefined-field
local findNextChapter = require('chapters/findNextChapter')

--- @return Chapter
local function makeChapter(fields)
  local chapter = {
    source_id = 'test',
    manga_id = 'test',
    downloaded = false,
    read = false,
    id = 'id-' .. (fields.volume_num or 'unknown') .. '-' .. (fields.chapter_num or 'unknown'),
    scanlator = 'test'
  }

  for key, value in pairs(fields) do
    chapter[key] = value
  end

  return chapter
end

describe('findNextChapter', function()
  it('should be nil when there is a single chapter', function()
    --- @type Chapter[]
    local chapters = {
      makeChapter({ volume_num = 1, chapter_num = 1 }),
    }
    local current_chapter = chapters[1]

    local next_chapter = findNextChapter(chapters, current_chapter)

    assert.is_nil(next_chapter)
  end)

  it('should be nil when current chapter is the last one', function()
    --- @type Chapter[]
    local chapters = {
      makeChapter({ volume_num = 1, chapter_num = 3 }),
      makeChapter({ volume_num = 1, chapter_num = 2 }),
      makeChapter({ volume_num = 1, chapter_num = 1 }),
    }
    local current_chapter = chapters[1]

    local next_chapter = findNextChapter(chapters, current_chapter)

    assert.is_nil(next_chapter)
  end)

  it('should find chapter with the closest chapter number after the current one when it exists', function()
    --- @type Chapter[]
    local chapters = {
      makeChapter({ volume_num = 1, chapter_num = 1.5 }),
      makeChapter({ volume_num = 1, chapter_num = 2 }),
      makeChapter({ volume_num = 1, chapter_num = 1 }),
    }
    local current_chapter = chapters[3]

    local next_chapter = findNextChapter(chapters, current_chapter)

    assert.is_not_nil(next_chapter)
    ---@diagnostic disable-next-line: need-check-nil
    assert.equal(1.5, next_chapter.chapter_num)
  end)

  it('should prefer chapters belonging to the same scanlation group', function()
    --- @type Chapter[]
    local chapters = {
      makeChapter({ volume_num = 1, chapter_num = 2, scanlator = 'cool scans' }),
      makeChapter({ volume_num = 1, chapter_num = 2, scanlator = 'fine scans' }),
      makeChapter({ volume_num = 1, chapter_num = 1, scanlator = 'cool scans' }),
    }
    local current_chapter = chapters[3]

    local next_chapter = findNextChapter(chapters, current_chapter)

    assert.is_not_nil(next_chapter)
    ---@diagnostic disable-next-line: need-check-nil
    assert.equal('cool scans', next_chapter.scanlator)
  end)

  it('should fallback to source order when chapter has no chapter number', function()
    --- @type Chapter[]
    local chapters = {
      makeChapter({ volume_num = 1, chapter_num = 2 }),
      makeChapter({ volume_num = 1, chapter_num = 1 }),
      makeChapter({ volume_num = 1, title = 'Prologue' }),
    }
    local current_chapter = chapters[3]
    local expected_next_chapter = chapters[2]

    local next_chapter = findNextChapter(chapters, current_chapter)

    assert.equal(expected_next_chapter, next_chapter)
  end)

  it('should use the chapter right after the current one with ascending order', function()
    --- @type Chapter[]
    local chapters = {
      makeChapter({ volume_num = 1, title = 'Prologue' }),
      makeChapter({ volume_num = 1, chapter_num = 1 }),
      makeChapter({ volume_num = 1, chapter_num = 2 }),
    }
    local current_chapter = chapters[1]
    local expected_next_chapter = chapters[2]

    local next_chapter = findNextChapter(chapters, current_chapter, false)

    assert.equal(expected_next_chapter, next_chapter)
  end)

  it('should pick the closest chapter published after the current one when numbers are unknown', function()
    --- @type Chapter[]
    local chapters = {
      makeChapter({ volume_num = 1, title = 'A', last_updated = 300 }),
      makeChapter({ volume_num = 1, title = 'B', last_updated = 100 }),
      makeChapter({ volume_num = 1, title = 'C', last_updated = 200 }),
    }
    local current_chapter = chapters[2]

    local next_chapter = findNextChapter(chapters, current_chapter)

    assert.is_not_nil(next_chapter)
    ---@diagnostic disable-next-line: need-check-nil
    assert.equal('C', next_chapter.title)
  end)
  it('should not crash when an unnumbered chapter comes before a numbered one', function()
    -- The crash of 2026-12-07: a chapter without a number but with a later
    -- date was picked first, then compared with a numbered chapter.
    local current_chapter = makeChapter({ chapter_num = 1, last_updated = 100 })
    local chapters = {
      makeChapter({ chapter_num = nil, last_updated = 300, title = 'Extra' }),
      makeChapter({ chapter_num = 2, last_updated = 200, title = 'Two' }),
      current_chapter,
    }

    local next_chapter = findNextChapter(chapters, current_chapter)

    assert.is_not_nil(next_chapter)
    ---@diagnostic disable-next-line: need-check-nil
    assert.equal('Two', next_chapter.title)
  end)

  it('should be nil when the current chapter is not in the list', function()
    local chapters = { makeChapter({ chapter_num = 1 }) }
    local missing = makeChapter({ volume_num = 9, chapter_num = 9 })
    missing.chapter_num = nil

    assert.is_nil(findNextChapter(chapters, missing))
  end)

  it('should go to the next volume when chapter numbers restart every volume', function()
    local current_chapter = makeChapter({ volume_num = 1, chapter_num = 10 })
    local chapters = {
      makeChapter({ volume_num = 2, chapter_num = 2 }),
      makeChapter({ volume_num = 2, chapter_num = 1 }),
      makeChapter({ volume_num = 2, chapter_num = 11 }),
      current_chapter,
      makeChapter({ volume_num = 1, chapter_num = 9 }),
    }

    local next_chapter = findNextChapter(chapters, current_chapter)

    ---@diagnostic disable-next-line: need-check-nil
    assert.same({ 2, 1 }, { next_chapter.volume_num, next_chapter.chapter_num })
  end)

  it('should follow chapter numbers when newer chapters have no volume yet', function()
    local current_chapter = makeChapter({ volume_num = 3, chapter_num = 30 })
    local chapters = {
      makeChapter({ chapter_num = 32 }),
      makeChapter({ chapter_num = 31 }),
      current_chapter,
    }

    local next_chapter = findNextChapter(chapters, current_chapter)

    ---@diagnostic disable-next-line: need-check-nil
    assert.equal(31, next_chapter.chapter_num)
  end)
end)
