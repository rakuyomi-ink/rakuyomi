---@diagnostic disable: undefined-global, undefined-field
local scrollEnds = require('chapters/scrollEnds')

local function state(page, vy, vh, py, ph)
  return { page = page, visible_area = { y = vy, h = vh }, page_area = { y = py or 0, h = ph or 1000 } }
end

describe('scrollEnds', function()
  it('is at the start with the top of page 1 on screen', function()
    assert.is_true(scrollEnds.atStart({ state(1, 0, 800), state(2, 0, 200) }))
  end)

  it('is at the start of a page cropped to its content', function()
    -- Cropping moves the page area down: its top is 40, not 0.
    assert.is_true(scrollEnds.atStart({ state(1, 40, 800, 40, 900) }))
  end)

  it('is not at the start further down page 1, or on a later page', function()
    assert.is_false(scrollEnds.atStart({ state(1, 120, 800) }))
    assert.is_false(scrollEnds.atStart({ state(2, 0, 800) }))
    assert.is_false(scrollEnds.atStart({}))
    assert.is_false(scrollEnds.atStart(nil))
  end)

  it('is at the end with the bottom of the last page on screen', function()
    assert.is_true(scrollEnds.atEnd({ state(9, 600, 400), state(10, 0, 1000) }, 10))
  end)

  it('is not at the end above the bottom of the last page', function()
    assert.is_false(scrollEnds.atEnd({ state(10, 100, 800) }, 10))
    assert.is_false(scrollEnds.atEnd({ state(9, 200, 800) }, 10))
    assert.is_false(scrollEnds.atEnd({ state(10, 0, 1000) }, nil))
  end)
end)
