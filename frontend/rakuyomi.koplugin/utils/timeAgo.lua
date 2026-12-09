local _ = require("gettext+")
local T = require("ffi/util").template

local N_ = _.ngettext

local MINUTE = 60
local HOUR = 60 * MINUTE
local DAY = 24 * HOUR
local WEEK = 7 * DAY
local MONTH = 30 * DAY
local YEAR = 365 * DAY

--- How long ago `ts` was, in full words: "just now", "1 minute ago",
--- "3 days ago". Every screen of the manga look writes times this way.
--- A time in the future (a clock set wrong) counts as just now.
--- @param ts number a Unix timestamp
--- @param now number|nil the current time; defaults to os.time()
--- @return string
local function timeAgo(ts, now)
  local diff = math.max(0, (now or os.time()) - ts)
  if diff < MINUTE then
    return _("just now")
  elseif diff < HOUR then
    local n = math.floor(diff / MINUTE)
    return T(N_("1 minute ago", "%1 minutes ago", n), n)
  elseif diff < DAY then
    local n = math.floor(diff / HOUR)
    return T(N_("1 hour ago", "%1 hours ago", n), n)
  elseif diff < WEEK then
    local n = math.floor(diff / DAY)
    return T(N_("1 day ago", "%1 days ago", n), n)
  elseif diff < MONTH then
    local n = math.floor(diff / WEEK)
    return T(N_("1 week ago", "%1 weeks ago", n), n)
  elseif diff < YEAR then
    -- Up to 364 days: never "12 months", which reads as a year.
    local n = math.min(11, math.floor(diff / MONTH))
    return T(N_("1 month ago", "%1 months ago", n), n)
  end
  local n = math.floor(diff / YEAR)
  return T(N_("1 year ago", "%1 years ago", n), n)
end

return timeAgo
