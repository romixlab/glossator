-- Headless check of opening a page in the browser, run by the glossator_cli integration tests:
-- nvim --headless -u NONE -l open.lua BIN FILE SITE LOCAL. FILE is a page whose repository has a preview command
-- in glossator's settings that is not running yet. <leader>vo must open SITE without starting the preview, then
-- <leader>vO must start it and open LOCAL. Exits 0 when both hold.
local bin, file, site, want = _G.arg[1], _G.arg[2], _G.arg[3], _G.arg[4]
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
if not vim.wait(5000, function() return #opened > 0 end, 20) then
  fail("<leader>vo opened nothing")
end
if opened[1] ~= site then
  fail("<leader>vo opened " .. opened[1] .. ", want " .. site)
end
vim.api.nvim_feedkeys(vim.keycode(" vO"), "x", false)
if not vim.wait(12000, function() return #opened > 1 end, 20) then
  fail("<leader>vO opened nothing")
end
if opened[2] ~= want then
  fail("<leader>vO opened " .. opened[2] .. ", want " .. want)
end
vim.cmd("qa!")
