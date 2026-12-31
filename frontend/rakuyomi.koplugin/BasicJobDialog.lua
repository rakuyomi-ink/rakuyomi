local InfoMessage = require("widgets/MangaNotice")
local ConfirmBox = require("widgets/MangaConfirm")
local UIManager = require("ui/uimanager")
local ErrorDialog = require("ErrorDialog")
local _ = require("gettext+")

--- @class BasicJobDialog
--- @field job Job|nil
--- @field show_parent unknown|nil
--- @field cancellation_requested boolean
--- @field dismiss_callback fun()|nil
--- @field title string|nil
--- @field success_message string|nil
--- @field error_prefix string|nil
--- @field cancel_message string|nil The question asked before cancelling.
--- @field confirm_box any The open cancel question, if any.
--- @field format_progress nil|fun(data: any):string|nil
--- @field extend any
--- @field new any
--- @field widget any
local BasicJobDialog = {
    show_parent = nil,
    -- The job.
    job = nil,
    -- If cancellation was requested.
    cancellation_requested = false,
    -- A callback to be called when dismissed.
    dismiss_callback = nil,
    title = nil,
    success_message = nil,
    error_prefix = nil,
    cancel_message = nil,
    confirm_box = nil,
    format_progress = nil,
    -- Current active widget (InfoMessage or ProgressbarDialog)
    widget = nil,
    widget_type = nil, -- 'info' or 'progress'
    is_finished = false,
    errors = {},
}

function BasicJobDialog:new(o)
    o = o or {}
    setmetatable(o, self)
    self.__index = self
    o.errors = {}
    return o
end

function BasicJobDialog:extend(o)
    o = o or {}
    setmetatable(o, self)
    self.__index = self
    return o
end

--- The number of steps in the job, or nil while it is not known yet.
local function getTotal(data)
    local total = data and (data.total or data.progress_max)
    if type(total) == "number" and total > 0 then
        return total
    end
end

--- Steps done so far: library refreshes report `current`, chapter
--- downloads `downloaded`.
local function getDone(data)
    return data.current or data.downloaded or 0
end

function BasicJobDialog:show()
    self:updateProgress()
end

function BasicJobDialog:updateProgress()
    -- Unschedule any remaining update calls we might have.
    UIManager:unschedule(self.updateProgress)

    local state = self.job:poll()

    if state.type == 'PENDING' then
        local data = state.body
        local wants_progress = getTotal(data) and not self.cancellation_requested
        local is_progress = self.widget_type == 'progress'

        -- The message stays while the cancel question is open above it.
        if not self.widget or (wants_progress and not is_progress and not self.confirm_box) then
            self:closeWidget()
            self:createWidget(data)
        end

        self:updateWidget(data)

        if not self.is_finished then
            UIManager:scheduleIn(1, self.updateProgress, self)
        end
    else
        self.is_finished = true
        self:onJobFinished(state)
    end
end

--- @private
function BasicJobDialog:closeWidget()
    if self.widget then
        -- The progress bar does not refresh the area it leaves by itself.
        UIManager:close(self.widget, "ui")
        self.widget = nil
    end
end

--- @private
function BasicJobDialog:createWidget(data)
    if self.cancellation_requested then
        self.widget_type = 'info'
        self.widget = InfoMessage:new {
            modal = false,
            text = _("Waiting until cancelled…"),
            dismissable = false,
        }
        UIManager:show(self.widget)
        return
    end

    local total = getTotal(data)
    if total then
        local ProgressbarDialog = require("ui/widget/progressbardialog")
        self.widget_type = 'progress'
        self.widget = ProgressbarDialog:new {
            title = self.title or _("Processing..."),
            subtitle = self:progressText(data),
            progress_max = total,
        }
    else
        self.widget_type = 'info'
        self.widget = InfoMessage:new {
            modal = false,
            text = self.title or _("Processing..."),
            dismissable = true,
        }
    end

    -- Both widgets close on any tap or key, which would only hide the job.
    -- They have no option to do something else, so replace the handlers.
    local function ask()
        self:confirmCancellation()
        return true
    end
    self.widget.onTapClose = ask
    self.widget.onAnyKeyPressed = ask
    self.widget.onDismiss = ask

    UIManager:show(self.widget, "ui")
end

--- Asks before cancelling: a tap anywhere gets here, even a stray one.
--- @private
function BasicJobDialog:confirmCancellation()
    if self.confirm_box then
        return
    end

    self.confirm_box = ConfirmBox:new {
        text = self.cancel_message or _("Cancel this operation?"),
        ok_callback = function()
            self.confirm_box = nil
            self:onCancellationRequested()
        end,
        cancel_callback = function()
            self.confirm_box = nil
        end,
    }
    UIManager:show(self.confirm_box)
end

--- @private
function BasicJobDialog:progressText(data)
    return self.format_progress and self.format_progress(data) or (getDone(data) .. " / " .. getTotal(data))
end

--- Moves the bar and its count, refreshing the display only on a change.
--- @private
function BasicJobDialog:updateProgressBar(data)
    local widget, total = self.widget, getTotal(data)
    if not total then
        return
    end

    local text = self:progressText(data)
    local percentage = math.min(getDone(data) / total, 1)
    if widget.subtitle == text and widget.progress_bar.percentage == percentage then
        return
    end

    widget.progress_bar:setPercentage(percentage)
    -- ProgressbarDialog cannot change its subtitle once built, so reach for
    -- it: frame > group > { title, subtitle, bar }.
    local group = widget[1][1]
    group[2]:setText(text)
    group:resetLayout()
    widget.subtitle = text

    UIManager:setDirty(widget, function()
        return "ui", widget[1].dimen
    end)
end

--- @private
function BasicJobDialog:updateWidget(data)
    if not self.widget or self.cancellation_requested then return end

    if self.widget_type == 'progress' then
        self:updateProgressBar(data)
    end

    if data and data.errors then
        for __, err in ipairs(data.errors) do
            local exists = false
            for __, existing_err in ipairs(self.errors) do
                if existing_err == err then
                    exists = true
                    break
                end
            end
            if not exists then
                table.insert(self.errors, err)
            end
        end
    end
end

function BasicJobDialog:onJobFinished(state)
    if self.confirm_box then
        UIManager:close(self.confirm_box)
        self.confirm_box = nil
    end
    self:closeWidget()

    if state.type == 'SUCCESS' then
        if state.body and type(state.body) == 'table' then
            -- Collect final errors if any
            for __, err in ipairs(state.body) do
                table.insert(self.errors, err)
            end
        end

        if #self.errors > 0 then
            ErrorDialog:show(self.error_prefix .. "\n\n" .. table.concat(self.errors, "\n"))
        elseif not self.cancellation_requested then
            UIManager:show(InfoMessage:new {
                text = self.success_message or _("Complete!")
            })
        else
            UIManager:show(InfoMessage:new {
                text = _("Cancelled!")
            })
        end
    elseif state.type == 'ERROR' then
        ErrorDialog:show((self.error_prefix or _("Error")) .. ": " .. (state.message or _("Unknown error")))
    end

    self:onDismiss()
end

function BasicJobDialog:onCancellationRequested()
    self:closeWidget()
    self.cancellation_requested = self.job:requestCancellation()

    UIManager:nextTick(function()
        if self.is_finished then return end
        self:updateProgress()
        -- Still running, and not because it finished in the meantime.
        if not self.cancellation_requested and not self.is_finished then
            ErrorDialog:show(_("Could not cancel, the operation is still running."))
        end
    end)
end

--- @private
function BasicJobDialog:onDismiss()
    if self.dismiss_callback ~= nil then
        self.dismiss_callback()
    end
end

return BasicJobDialog
