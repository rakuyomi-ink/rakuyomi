---@diagnostic disable: undefined-global, undefined-field
-- luacheck: read globals before_each after_each
local shown, closed, ticks, errors

local function widgetClass(kind)
  return {
    new = function(_, fields)
      fields.kind = kind
      -- KOReader's own handlers only close the widget.
      fields.onTapClose = function(self) closed[#closed + 1] = self end
      fields.onAnyKeyPressed = fields.onTapClose
      return fields
    end,
  }
end

local ProgressbarDialog = {
  new = function(_, fields)
    fields = widgetClass('progress').new(nil, fields)
    fields.progress_bar = {
      percentage = 0,
      setPercentage = function(self, percentage) self.percentage = percentage end,
    }
    -- Same nesting as KOReader's: frame > group > { title, subtitle, bar }.
    local count = { setText = function(self, text) self.text = text end, text = fields.subtitle }
    fields[1] = { { {}, count, fields.progress_bar, resetLayout = function() end } }
    fields.count = count
    fields.reportProgress = function() end
    return fields
  end,
}

local STUBS = {
  ["gettext+"] = function(text) return text end,
  ["widgets/MangaNotice"] = widgetClass('info'),
  ["widgets/MangaConfirm"] = widgetClass('confirm'),
  ["ui/widget/progressbardialog"] = ProgressbarDialog,
  ["ErrorDialog"] = { show = function(_, message) errors[#errors + 1] = message end },
  ["ui/uimanager"] = {
    show = function(_, widget) shown[#shown + 1] = widget end,
    close = function(_, widget) closed[#closed + 1] = widget end,
    unschedule = function() end,
    scheduleIn = function() end,
    setDirty = function() end,
    nextTick = function(_, callback, ...)
      local args = { ... }
      ticks[#ticks + 1] = function() callback((table.unpack or unpack)(args)) end
    end,
  },
}

local function newJob(body)
  return {
    state = { type = 'PENDING', body = body },
    cancellations = 0,
    accepts = true,
    poll = function(self) return self.state end,
    requestCancellation = function(self)
      self.cancellations = self.cancellations + 1
      return self.accepts
    end,
  }
end

local function last() return shown[#shown] end

local function runTicks()
  local pending = ticks
  ticks = {}
  for _, tick in ipairs(pending) do tick() end
end

describe('BasicJobDialog', function()
  local saved, DownloadDialog, BasicJobDialog

  before_each(function()
    shown, closed, ticks, errors = {}, {}, {}, {}
    saved = {}
    for name, stub in pairs(STUBS) do
      saved[name] = package.loaded[name]
      package.loaded[name] = stub
    end
    package.loaded["BasicJobDialog"] = nil
    package.loaded["DownloadUnreadChaptersJobDialog"] = nil
    BasicJobDialog = require("BasicJobDialog")
    DownloadDialog = require("DownloadUnreadChaptersJobDialog")
  end)

  after_each(function()
    for name in pairs(STUBS) do
      package.loaded[name] = saved[name]
    end
    package.loaded["BasicJobDialog"] = nil
    package.loaded["DownloadUnreadChaptersJobDialog"] = nil
  end)

  it('cancels a bulk download when the bar is tapped and the question confirmed', function()
    local job = newJob({ downloaded = 1, total = 4 })
    local dialog = DownloadDialog:new({ job = job })
    dialog:show()
    assert.equal('progress', last().kind)

    last():onTapClose()
    assert.equal('confirm', last().kind)
    assert.equal(0, job.cancellations)

    last().ok_callback()
    runTicks()
    assert.equal(1, job.cancellations)
    assert.equal('Waiting until cancelled…', last().text)
    assert.is_false(last().dismissable)

    job.state = { type = 'SUCCESS' }
    dialog:updateProgress()
    assert.equal('Cancelled!', last().text)
  end)

  it('keeps downloading when the question is declined', function()
    local job = newJob({ downloaded = 1, total = 4 })
    local dialog = DownloadDialog:new({ job = job })
    dialog:show()
    local bar = last()

    bar:onTapClose()
    last().cancel_callback()
    dialog:updateProgress()
    assert.equal(0, job.cancellations)
    assert.equal(bar, dialog.widget)
    assert.equal(0, #closed)

    bar:onTapClose()
    assert.equal('confirm', last().kind)
  end)

  it('asks only once however often the bar is tapped', function()
    DownloadDialog:new({ job = newJob({ downloaded = 1, total = 4 }) }):show()
    local bar = last()
    bar:onTapClose()
    bar:onTapClose()
    assert.equal(2, #shown)
  end)

  it('cancels before the number of chapters is known', function()
    local job = newJob({ type = 'INITIALIZING' })
    DownloadDialog:new({ job = job }):show()
    assert.equal('info', last().kind)
    last():onTapClose()
    last().ok_callback()
    assert.equal(1, job.cancellations)
  end)

  it('moves the bar and the count as chapters download', function()
    local job = newJob({ downloaded = 1, total = 4 })
    local dialog = DownloadDialog:new({ job = job })
    dialog:show()
    assert.equal('1 / 4', last().count.text)
    assert.equal(0.25, last().progress_bar.percentage)

    job.state = { type = 'PENDING', body = { downloaded = 3, total = 4 } }
    dialog:updateProgress()
    assert.equal(1, #shown)
    assert.equal('3 / 4', last().count.text)
    assert.equal(0.75, last().progress_bar.percentage)
  end)

  it('follows library refreshes, with their own text', function()
    BasicJobDialog:new({
      job = newJob({ type = 'REFRESHING', current = 1, total = 2 }),
      format_progress = function(data) return "Progress: " .. data.current .. " / " .. data.total end,
    }):show()
    assert.equal('Progress: 1 / 2', last().count.text)
    assert.equal(0.5, last().progress_bar.percentage)
  end)

  it('says so and keeps following when the job cannot be cancelled', function()
    local job = newJob({ downloaded = 1, total = 4 })
    job.accepts = false
    local dialog = DownloadDialog:new({ job = job })
    dialog:show()
    last():onTapClose()
    last().ok_callback()
    runTicks()
    assert.equal(1, #errors)
    assert.equal('progress', dialog.widget.kind)
  end)

  it('closes the question when the job finishes first', function()
    local job = newJob({ downloaded = 3, total = 4 })
    local dismissed = 0
    local dialog = DownloadDialog:new({ job = job, dismiss_callback = function() dismissed = dismissed + 1 end })
    dialog:show()
    last():onTapClose()
    local question = last()
    job.state = { type = 'SUCCESS' }
    dialog:updateProgress()
    assert.equal(question, closed[1])
    assert.equal('Download complete!', last().text)
    assert.equal(1, dismissed)
  end)
end)
