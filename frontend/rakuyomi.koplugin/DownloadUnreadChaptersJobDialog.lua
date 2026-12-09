local BasicJobDialog = require("BasicJobDialog")
local _ = require("gettext+")

--- @class DownloadUnreadChaptersJobDialog: BasicJobDialog
local DownloadUnreadChaptersJobDialog = BasicJobDialog:extend {
  title = _("Downloading chapters, this will take a while…"),
  success_message = _('Download complete!'),
  error_prefix = _("An error occurred while downloading chapters"),
}

--- A plain function, not a method: BasicJobDialog calls
--- `self.format_progress(data)`, the way a `format_progress` passed to
--- `new` is called.
--- @param data any
--- @return string|nil
function DownloadUnreadChaptersJobDialog.format_progress(data)
  if not data or data.type == 'INITIALIZING' or data.downloaded == nil or data.total == nil then
    return nil
  end

  return data.downloaded .. ' / ' .. data.total
end

function DownloadUnreadChaptersJobDialog:onCancellationRequested()
  BasicJobDialog.onCancellationRequested(self)
  self.success_message = _("Download cancelled!")
end

return DownloadUnreadChaptersJobDialog
