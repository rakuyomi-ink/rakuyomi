---@diagnostic disable: undefined-global, undefined-field
local findPreviousChapter = require('chapters/findPreviousChapter')

--- @return Chapter
local function makeChapter(fields)
  local chapter = {
    source_id = 'test',
    manga_id = 'test',
    id = 'id-' .. (fields.volume_num or 'x') .. '-' .. (fields.chapter_num or fields.title or 'x'),
    scanlator = 'test',
  }
  for key, value in pairs(fields) do
    chapter[key] = value
  end
  return chapter
end

describe('findPreviousChapter', function()
  it('should be nil for the first chapter', function()
    local chapters = { makeChapter({ chapter_num = 2 }), makeChapter({ chapter_num = 1 }) }
    assert.is_nil(findPreviousChapter(chapters, chapters[2]))
  end)

  it('should find the closest earlier chapter', function()
    local current_chapter = makeChapter({ chapter_num = 3 })
    local chapters = { current_chapter, makeChapter({ chapter_num = 2.5 }), makeChapter({ chapter_num = 1 }) }
    assert.equal(2.5, findPreviousChapter(chapters, current_chapter).chapter_num)
  end)

  it('should go back to the previous volume when chapter numbers restart every volume', function()
    local current_chapter = makeChapter({ volume_num = 2, chapter_num = 1 })
    local chapters = {
      makeChapter({ volume_num = 2, chapter_num = 2 }),
      current_chapter,
      makeChapter({ volume_num = 1, chapter_num = 10 }),
      makeChapter({ volume_num = 1, chapter_num = 9 }),
    }
    local prev = findPreviousChapter(chapters, current_chapter)
    assert.same({ 1, 10 }, { prev.volume_num, prev.chapter_num })
  end)

  it('should prefer the same scanlation group', function()
    local current_chapter = makeChapter({ chapter_num = 2, scanlator = 'cool' })
    local chapters = {
      current_chapter,
      makeChapter({ chapter_num = 1, scanlator = 'fine', title = 'fine' }),
      makeChapter({ chapter_num = 1, scanlator = 'cool', title = 'cool' }),
    }
    assert.equal('cool', findPreviousChapter(chapters, current_chapter).scanlator)
  end)

  it('should not crash when an unnumbered chapter is met before a numbered one', function()
    local current_chapter = makeChapter({ chapter_num = 3, last_updated = 300 })
    local chapters = {
      current_chapter,
      makeChapter({ title = 'Extra', last_updated = 250 }),
      makeChapter({ chapter_num = 2, last_updated = 200, title = 'Two' }),
    }
    assert.equal('Two', findPreviousChapter(chapters, current_chapter).title)
  end)

  it('should use the publish date when numbers are unknown', function()
    local current_chapter = makeChapter({ title = 'C', last_updated = 300 })
    local chapters = {
      makeChapter({ title = 'A', last_updated = 100 }),
      current_chapter,
      makeChapter({ title = 'B', last_updated = 200 }),
    }
    assert.equal('B', findPreviousChapter(chapters, current_chapter).title)
  end)
end)
