---@diagnostic disable: undefined-global, undefined-field
_G.MangaViewer = { DefaultViewer = 0, Rtl = 1, Ltr = 2, Vertical = 3, Scroll = 4 }
package.loaded["ui/uimanager"] = { show = function() end, close = function() end }
package.loaded["gettext+"] = function(text) return text end
package.loaded["Icons"] = { FA_CHECK = "v" }
package.loaded["widgets/MangaNotice"] = { new = function(_, o) return o end }
package.loaded["widgets/MangaMenu"] = { new = function(_, o) return o end }
local ReadingDirectionDialog = require("ReadingDirectionDialog")

describe('ReadingDirectionDialog', function()
  it('names every viewer shortly for the toolbar', function()
    assert.equal("RTL", ReadingDirectionDialog.shortLabel(MangaViewer.Rtl))
    assert.equal("LTR", ReadingDirectionDialog.shortLabel(MangaViewer.Ltr))
    assert.equal("VERTICAL", ReadingDirectionDialog.shortLabel(MangaViewer.Vertical))
    assert.equal("SCROLL", ReadingDirectionDialog.shortLabel(MangaViewer.Scroll))
    assert.equal("AUTO", ReadingDirectionDialog.shortLabel(MangaViewer.DefaultViewer))
  end)

  it('falls back to AUTO for an unknown viewer', function()
    assert.equal("AUTO", ReadingDirectionDialog.shortLabel(nil))
  end)

  it('offers right to left first, as most manga read', function()
    assert.equal(MangaViewer.Rtl, ReadingDirectionDialog.choices()[1].viewer)
    assert.equal(4, #ReadingDirectionDialog.choices())
  end)
end)
