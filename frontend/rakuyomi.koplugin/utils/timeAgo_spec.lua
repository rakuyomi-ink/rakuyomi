---@diagnostic disable: undefined-global, undefined-field

-- KOReader's gettext and template helpers are not available outside
-- KOReader: stand-ins that behave like them for untranslated English.
package.preload['gettext+'] = function()
  return setmetatable({
    ngettext = function(singular, plural, n)
      return n == 1 and singular or plural
    end,
  }, {
    __call = function(_, text) return text end,
  })
end
package.preload['ffi/util'] = function()
  return {
    template = function(text, ...)
      local args = { ... }
      return (text:gsub('%%(%d)', function(i) return tostring(args[tonumber(i)]) end))
    end,
  }
end

local timeAgo = require('utils/timeAgo')

local NOW = 1800000000

describe('timeAgo', function()
  it('should say just now for less than a minute', function()
    assert.equal('just now', timeAgo(NOW - 59, NOW))
  end)

  it('should treat a time in the future as just now', function()
    assert.equal('just now', timeAgo(NOW + 3600, NOW))
  end)

  it('should use the singular for one unit', function()
    assert.equal('1 minute ago', timeAgo(NOW - 60, NOW))
    assert.equal('1 hour ago', timeAgo(NOW - 3600, NOW))
    assert.equal('1 day ago', timeAgo(NOW - 86400, NOW))
  end)

  it('should use the plural and round down', function()
    assert.equal('39 minutes ago', timeAgo(NOW - 39 * 60 - 30, NOW))
    assert.equal('23 hours ago', timeAgo(NOW - 86399, NOW))
    assert.equal('3 weeks ago', timeAgo(NOW - 21 * 86400, NOW))
    assert.equal('11 months ago', timeAgo(NOW - 364 * 86400, NOW))
    assert.equal('2 years ago', timeAgo(NOW - 2 * 365 * 86400, NOW))
  end)
end)
