--- Turns the Markdown (and bits of HTML) that sources put in manga
--- descriptions into plain text for KOReader's text widgets, which would
--- otherwise show the marks themselves: ***bold***, [links](url), ### headings.
---
--- It keeps the words and the line breaks and drops the formatting. List
--- items become "• item". Backslash escapes like \* keep their character.

local ENTITIES = {
  amp = "&", lt = "<", gt = ">", quot = '"', apos = "'", nbsp = " ",
}

-- Escaped characters are swapped for these markers while the formatting is
-- stripped, then put back, so "\*" survives as a literal "*".
local ESCAPABLE = "[\\`*_{}%[%]()#+%-.!~>|]"
local MARK_OPEN, MARK_CLOSE = "\1", "\2"

local function protectEscapes(text)
  return (text:gsub("\\(" .. ESCAPABLE .. ")", function(char)
    return MARK_OPEN .. string.byte(char) .. MARK_CLOSE
  end))
end

local function restoreEscapes(text)
  return (text:gsub(MARK_OPEN .. "(%d+)" .. MARK_CLOSE, function(code)
    return string.char(tonumber(code))
  end))
end

local function decodeEntities(text)
  text = text:gsub("&#(%d+);", function(code)
    local n = tonumber(code)
    return n and n < 128 and string.char(n) or nil
  end)
  return (text:gsub("&(%a+);", function(name)
    return ENTITIES[name:lower()]
  end))
end

--- One line, outside of code: headings, quotes, list markers and rules.
local function plainLine(line)
  -- Rule lines such as --- or ***, possibly with spaces: drop them.
  if line:match("^%s*[-*_=]%s*[-*_=]%s*[-*_=][-*_=%s]*$") then
    return nil
  end
  line = line:gsub("^%s*#+%s*", "")          -- ### Heading
  line = line:gsub("^%s*>+%s?", "")          -- > quote
  line = line:gsub("^(%s*)[-*+]%s+", "%1• ") -- - item
  return line
end

--- @param text string|nil
--- @return string|nil the plain text, or nil when nothing is left
local function plainMarkdown(text)
  if not text or text == "" then
    return nil
  end
  text = text:gsub("\r\n?", "\n")
  text = protectEscapes(text)

  -- HTML that sources sometimes mix in.
  text = text:gsub("<[Bb][Rr]%s*/?>", "\n")
  text = text:gsub("</?[Pp]>", "\n")
  text = text:gsub("<[^>\n]+>", "")
  text = decodeEntities(text)

  -- Images go, links keep their text, autolinks keep their address.
  text = text:gsub("!%[[^%]\n]*%]%([^)\n]*%)", "")
  text = text:gsub("%[([^%]\n]+)%]%([^)\n]*%)", "%1")
  text = text:gsub("%[([^%]\n]+)%]%[[^%]\n]*%]", "%1")

  -- Line by line: headings, quotes, lists, rules.
  local lines = {}
  for line in (text .. "\n"):gmatch("(.-)\n") do
    local plain = plainLine(line)
    if plain then
      table.insert(lines, plain)
    end
  end
  text = table.concat(lines, "\n")

  -- Emphasis and code marks around words: ***bold***, _italic_, ~~gone~~, `code`.
  text = text:gsub("%*+", "")
  text = text:gsub("%f[%w_]_+([^_\n]-)_+%f[^%w_]", "%1")
  text = text:gsub("~~([^~\n]-)~~", "%1")
  text = text:gsub("`+([^`\n]-)`+", "%1")

  text = restoreEscapes(text)

  -- Tidy spacing: no trailing spaces, at most one empty line in a row.
  text = text:gsub("[ \t]+\n", "\n")
  text = text:gsub("\n\n\n+", "\n\n")
  text = text:gsub("^%s+", ""):gsub("%s+$", "")
  if text == "" then
    return nil
  end
  return text
end

return plainMarkdown
