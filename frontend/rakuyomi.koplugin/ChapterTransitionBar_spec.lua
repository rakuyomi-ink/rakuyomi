---@diagnostic disable: undefined-global, undefined-field
-- Drives ChapterTransitionBar through stand-ins for the KOReader modules it
-- uses: which bar shows on which page, and what a tap on it does.

local SCREEN_W, SCREEN_H = 1000, 1400

local mirrored_ui = false
local now = 0

local function widget(kind)
  local class = {}
  function class:new(o)
    o = o or {}
    o.kind = kind
    return setmetatable(o, { __index = class })
  end
  function class:getSize()
    return { w = SCREEN_W, h = 200 }
  end
  function class:paintTo() end
  return class
end

local stubs = {
  ["ui/bidi"] = { mirroredUILayout = function() return mirrored_ui end },
  ["device"] = { screen = { getWidth = function() return SCREEN_W end, getHeight = function() return SCREEN_H end } },
  ["ui/widget/horizontalgroup"] = widget("hgroup"),
  ["ui/widget/horizontalspan"] = widget("hspan"),
  ["ui/widget/container/framecontainer"] = widget("frame"),
  ["ui/widget/verticalgroup"] = widget("vgroup"),
  ["ui/time"] = { s = function(n) return n end, now = function() return now end },
  ["ui/uimanager"] = { setDirty = function() end },
  ["gettext+"] = function(text) return text end,
  ["widgets/MangaStyle"] = {
    px = function(n) return n end,
    MARGIN = 40,
    GAP = 16,
    RULE_THICK = 8,
    SUBTLE = "subtle",
    PAPER = "paper",
    text = function(o) return { kind = "text", text = o.text } end,
    textButton = function(o) return { kind = "button", text = o.text, dark = o.dark } end,
    rule = function() return { kind = "rule" } end,
    vspace = function() return { kind = "vspace" } end,
  },
}
for name, module in pairs(stubs) do
  package.loaded[name] = module
end
package.loaded["ChapterTransitionBar"] = nil
local ChapterTransitionBar = require("ChapterTransitionBar")

--- A fake ReaderUI showing a chapter of `pages` pages.
local function fakeUi(pages)
  local ui = {
    zones = {},
    view = { inverse_reading_order = false },
    paging = { current_page = 1 },
    document = { getPageCount = function() return pages end },
  }
  function ui:registerTouchZones(zones)
    for __, zone in ipairs(zones) do
      self.zones[zone.id] = zone
    end
  end
  function ui.view:registerViewModule(_name, module)
    ui.module = module
  end
  return ui
end

local function chapter(num)
  return { id = "ch" .. num, chapter_num = num }
end

local function setup(opts)
  opts = opts or {}
  local ui = fakeUi(opts.pages or 10)
  ui.view.inverse_reading_order = opts.rtl or false
  local calls = {}
  local function record(name)
    return function() table.insert(calls, name) end
  end
  local bar = ChapterTransitionBar.attach(ui, {
    info = function()
      local info = { current = chapter(5) }
      if not opts.no_next then info.next = chapter(6) end
      if not opts.no_previous then info.previous = chapter(4) end
      return info
    end,
    on_chapters = record("chapters"),
    on_next = record("next"),
    on_previous = record("previous"),
    on_home = record("home"),
  })
  local function paint()
    bar.paintTo(bar, nil, 0, 0)
  end
  local function tap(x)
    now = now + 10 -- past the cooldown
    paint()
    -- The middle of the buttons: 22 px of padding under 84 px buttons.
    return ui.zones.rakuyomi_chapter_end_bar.handler({ pos = { x = x, y = SCREEN_H - 22 - 42 } })
  end
  return ui, bar, calls, paint, tap
end

describe('ChapterTransitionBar', function()
  it('lets taps through while no bar is up', function()
    local ui, bar, calls, __, tap = setup()
    ui.paging.current_page = 10
    assert.is_false(tap(900))
    assert.is_false(bar.visible)
    assert.same({}, calls)
  end)

  it('shows the end bar once, then lets the chapter end', function()
    local ui, bar = setup()
    ui.paging.current_page = 10
    assert.is_true(bar.showEndOnce())
    assert.is_false(bar.showEndOnce())
    assert.is_true(bar.endShown())
  end)

  it('puts NEXT CHAPTER on the right when pages turn left to right', function()
    local ui, bar, calls, __, tap = setup()
    ui.paging.current_page = 10
    bar.showEndOnce()
    tap(900)
    tap(100)
    assert.same({ "next", "chapters" }, calls)
  end)

  it('puts NEXT CHAPTER on the left when pages turn right to left', function()
    local ui, bar, calls, __, tap = setup({ rtl = true })
    ui.paging.current_page = 10
    bar.showEndOnce()
    tap(100)
    assert.same({ "next" }, calls)
  end)

  it('follows a reading direction changed while the bar is up', function()
    local ui, bar, calls, __, tap = setup()
    ui.paging.current_page = 10
    bar.showEndOnce()
    ui.view.inverse_reading_order = true
    tap(100)
    assert.same({ "next" }, calls)
  end)

  it('follows mirrored tap zones in right-to-left UI languages', function()
    mirrored_ui = true
    local ui, bar, calls, __, tap = setup()
    ui.paging.current_page = 10
    bar.showEndOnce()
    tap(100)
    mirrored_ui = false
    assert.same({ "next" }, calls)
  end)

  it('hides the end bar when leaving the last page', function()
    local ui, bar, calls, paint, tap = setup()
    ui.paging.current_page = 10
    bar.showEndOnce()
    paint()
    assert.is_true(bar.visible)
    ui.paging.current_page = 9
    assert.is_false(tap(900))
    assert.is_false(bar.visible)
    assert.same({}, calls)
    -- Back on the last page, paging on brings the bar up again first.
    ui.paging.current_page = 10
    assert.is_true(bar.showEndOnce())
  end)

  it('shows the start bar with PREVIOUS on the backward side', function()
    local ui, bar, calls, paint, tap = setup()
    ui.paging.current_page = 1
    paint()
    assert.is_true(bar.showStartOnce())
    tap(100)
    tap(900)
    assert.same({ "previous", "chapters" }, calls)
  end)

  it('puts PREVIOUS on the right when pages turn right to left', function()
    local ui, bar, calls, paint, tap = setup({ rtl = true })
    ui.paging.current_page = 1
    paint()
    bar.showStartOnce()
    tap(900)
    assert.same({ "previous" }, calls)
  end)

  it('offers HOME on the first chapter and FINISH on the last', function()
    local ui, bar, calls, __, tap = setup({ no_previous = true, no_next = true })
    bar.showStartOnce()
    tap(100)
    ui.paging.current_page = 10
    bar.showEndOnce()
    tap(900)
    assert.same({ "home", "next" }, calls)
  end)

  it('passes on taps that miss the buttons', function()
    local ui, bar, calls, paint, tap = setup()
    ui.paging.current_page = 10
    bar.showEndOnce()
    -- Between the buttons, then under them (the bottom-menu tap zone).
    assert.is_false(tap(SCREEN_W / 2))
    paint()
    assert.is_false(ui.zones.rakuyomi_chapter_end_bar.handler({ pos = { x = 900, y = SCREEN_H - 5 } }))
    assert.same({}, calls)
  end)

  it('counts a quick double tap once', function()
    local ui, bar, calls, paint = setup()
    ui.paging.current_page = 10
    bar.showEndOnce()
    paint()
    local handler = ui.zones.rakuyomi_chapter_end_bar.handler
    now = now + 10
    handler({ pos = { x = 900, y = SCREEN_H - 60 } })
    now = now + 0.2
    handler({ pos = { x = 900, y = SCREEN_H - 60 } })
    assert.same({ "next" }, calls)
  end)

  it('finds the first and last page in continuous mode', function()
    local ui, bar = setup()
    ui.view.page_scroll = true
    ui.view.page_states = { { page = 1 }, { page = 2 } }
    assert.is_true(bar.firstPageShown())
    assert.is_false(bar.lastPageShown())
    ui.view.page_states = { { page = 9 }, { page = 10 } }
    assert.is_false(bar.firstPageShown())
    assert.is_true(bar.lastPageShown())
  end)
end)
