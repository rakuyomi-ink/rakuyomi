local plainMarkdown = require("utils/plainMarkdown")

describe("plainMarkdown", function()
  it("drops bold and italic marks of any length", function()
    assert.are.equal("bold and italic and both", plainMarkdown("**bold** and *italic* and ***both***"))
    assert.are.equal("under and score", plainMarkdown("__under__ and _score_"))
  end)

  it("keeps underscores inside words", function()
    assert.are.equal("see file_name_here", plainMarkdown("see file_name_here"))
  end)

  it("keeps escaped characters", function()
    assert.are.equal("5*3 and *not italic*", plainMarkdown("5\\*3 and \\*not italic\\*"))
  end)

  it("keeps the text of links and drops images", function()
    assert.are.equal("Read on MangaDex now", plainMarkdown("Read on [MangaDex](https://mangadex.org) now![cover](x.png)"))
  end)

  it("drops headings, quotes and rule lines, and turns lists into bullets", function()
    local input = "### Synopsis\n> A story.\n---\n- one\n* two\n___"
    assert.are.equal("Synopsis\nA story.\n• one\n• two", plainMarkdown(input))
  end)

  it("handles the HTML some sources mix in", function()
    assert.are.equal("Line one\nLine two & more", plainMarkdown("Line one<br>Line <b>two</b> &amp; more"))
  end)

  it("tidies blank lines and returns nil for nothing", function()
    assert.are.equal("a\n\nb", plainMarkdown("a\n\n\n\n\nb"))
    assert.is_nil(plainMarkdown(""))
    assert.is_nil(plainMarkdown(nil))
    assert.is_nil(plainMarkdown("***\n---"))
  end)

  it("cleans a real description", function()
    local input = "A youth named Kiriyama Rei...\n\n___\n- **Won the 4th Manga Taisho Award in 2011**\n-  **Won the 18th Osamu Tezuka Cultural Grand Prize in 2014**"
    assert.are.equal("A youth named Kiriyama Rei...\n\n• Won the 4th Manga Taisho Award in 2011\n• Won the 18th Osamu Tezuka Cultural Grand Prize in 2014", plainMarkdown(input))
  end)
end)
