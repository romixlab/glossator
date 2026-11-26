-- Headless check of the book keys, run by the glossator_cli integration tests:
-- nvim --headless -u NONE -l book.lua BIN FILE, FILE the first page of a three-page book whose second page is read.
-- Exits 0 when every step holds, else prints the failure and exits 1.
local bin, file = _G.arg[1], _G.arg[2]
local notes = {}
local function fail(msg)
  io.stderr:write("book: " .. msg .. "; notes: " .. table.concat(notes, " | ") .. "\n")
  os.exit(1)
end
vim.notify = function(msg) table.insert(notes, msg) end
vim.opt.rtp:prepend(vim.fs.dirname(vim.fs.dirname(debug.getinfo(1, "S").source:sub(2))))
vim.g.mapleader = " "
local g = require("glossator")
g.setup({ cmd = bin })
vim.cmd.edit(file)

local function now_at(want, what)
  if not vim.wait(5000, function() return vim.api.nvim_buf_get_name(0):sub(-#want) == want end, 20) then
    fail(string.format("%s: want %s, at %s", what, want, vim.api.nvim_buf_get_name(0)))
  end
end

local function press(keys)
  vim.api.nvim_feedkeys(vim.keycode(keys), "x", false)
end

press("]p")
now_at("docs/b.md", "]p")
press("]p")
now_at("docs/c/d.md", "]p across sections")
press("[p")
now_at("docs/b.md", "[p")
press("[p")
now_at("docs/a.md", "[p")
press(" vn")
now_at("docs/c/d.md", "next unread skips the read page")
