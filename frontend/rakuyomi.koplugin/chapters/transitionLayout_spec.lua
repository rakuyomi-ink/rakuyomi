---@diagnostic disable: undefined-global, undefined-field
local transitionLayout = require('chapters/transitionLayout')

describe('transitionLayout', function()
  describe('end of chapter', function()
    it('puts NEXT on the right when pages turn left to right', function()
      local layout = transitionLayout.compute("end", true, false, false)
      assert.same({ left = "chapters", right = "next", primary = "next" }, layout)
    end)

    it('puts NEXT on the left when pages turn right to left (manga)', function()
      local layout = transitionLayout.compute("end", true, true, false)
      assert.same({ left = "next", right = "chapters", primary = "next" }, layout)
    end)

    it('follows mirrored tap zones in right-to-left UI languages', function()
      assert.equal("next", transitionLayout.compute("end", true, false, true).left)
      assert.equal("next", transitionLayout.compute("end", true, true, true).right)
    end)

    it('offers FINISH when there is no next chapter', function()
      local layout = transitionLayout.compute("end", false, false, false)
      assert.same({ left = "chapters", right = "finish", primary = "finish" }, layout)
    end)
  end)

  describe('start of chapter', function()
    it('puts PREVIOUS on the left when pages turn left to right', function()
      local layout = transitionLayout.compute("start", true, false, false)
      assert.same({ left = "previous", right = "chapters", primary = "previous" }, layout)
    end)

    it('puts PREVIOUS on the right when pages turn right to left (manga)', function()
      local layout = transitionLayout.compute("start", true, true, false)
      assert.same({ left = "chapters", right = "previous", primary = "previous" }, layout)
    end)

    it('offers HOME when there is no previous chapter', function()
      assert.equal("home", transitionLayout.compute("start", false, false, false).primary)
    end)
  end)

  it('keeps the main button on the side of the page-turn taps going its way', function()
    for __, rtl in ipairs({ false, true }) do
      for __, mirrored in ipairs({ false, true }) do
        local forward_left = transitionLayout.forwardOnLeft(rtl, mirrored)
        local finish = transitionLayout.compute("end", true, rtl, mirrored)
        local start = transitionLayout.compute("start", true, rtl, mirrored)
        assert.equal(forward_left, finish.left == "next")
        assert.equal(not forward_left, start.left == "previous")
      end
    end
  end)

  describe('actionAt', function()
    local layout = { left = "chapters", right = "next" }

    it('maps each half of the screen to its button', function()
      assert.equal("chapters", transitionLayout.actionAt(layout, 100, 1000, 10))
      assert.equal("next", transitionLayout.actionAt(layout, 900, 1000, 10))
    end)

    it('ignores taps in the gap between the buttons', function()
      assert.is_nil(transitionLayout.actionAt(layout, 500, 1000, 10))
      assert.is_nil(transitionLayout.actionAt(layout, 509, 1000, 10))
      assert.equal("next", transitionLayout.actionAt(layout, 511, 1000, 10))
    end)
  end)
end)
