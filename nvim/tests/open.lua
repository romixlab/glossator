-- Headless check of opening a page in the browser, run by the glossator_cli integration tests:
-- nvim --headless -u NONE -l open.lua BIN FILE WANT. FILE is a page whose repository has a preview command in
-- glossator's settings that is not running yet; WANT is the address the browser must get. Exits 0 when it does.
local bin, file, want = _G.arg[1], _G.arg[2], _G.arg[3]
local notes = {}
local opened = {}
local function fail(msg)
  io.stderr:write("open: " .. msg .. "; notes: " .. table.concat(notes, " | ") .. "\n")
  os.exit(1)
end
vim.notify = function(msg) table.insert(notes, msg) end
vim.ui.open = function(url) table.insert(opened, url) end
vim.opt.rtp:prepend(vim.fs.dirname(vim.fs.dirname(debug.getinfo(1, "S").source:sub(2))))
vim.g.mapleader = " "
local g = require("glossator")
g.setup({ cmd = bin, preview_poll_ms = 50, preview_wait_ms = 10000 })
vim.cmd.edit(file)
vim.api.nvim_win_set_cursor(0, { 4, 0 })
vim.api.nvim_feedkeys(vim.keycode(" vo"), "x", false)
if not vim.wait(12000, function() return #opened > 0 end, 20) then
  fail("nothing opened")
end
if opened[1] ~= want then
  fail("opened " .. opened[1] .. ", want " .. want)
end
vim.cmd("qa!")
