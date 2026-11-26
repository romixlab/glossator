-- Headless check of the plugin, run by the glossator_cli integration tests:
-- nvim --headless -u NONE -l smoke.lua BIN FILE. Exits 0 when every step holds, else prints the failure and exits 1.
local bin, file = _G.arg[1], _G.arg[2]
local function fail(msg)
  io.stderr:write("smoke: " .. msg .. "\n")
  os.exit(1)
end
local notes = {}
vim.notify = function(msg) table.insert(notes, msg) end
vim.opt.rtp:prepend(vim.fs.dirname(vim.fs.dirname(debug.getinfo(1, "S").source:sub(2))))
local g = require("glossator")
g.setup({ cmd = bin })
vim.cmd.edit(file)
local buf = vim.api.nvim_get_current_buf()
local ns = vim.api.nvim_get_namespaces().glossator

local function marks_where(hl)
  local lines = {}
  for _, m in ipairs(vim.api.nvim_buf_get_extmarks(buf, ns, 0, -1, { details = true })) do
    if m[4].sign_hl_group == hl then
      table.insert(lines, m[2] + 1)
    end
  end
  table.sort(lines)
  return table.concat(lines, ",")
end

local function wait_for(what, want, hl)
  local ok = vim.wait(5000, function() return marks_where(hl) == want end, 20)
  if not ok then
    fail(string.format("%s: want %s lines %q, have %q; notes: %s", what, hl, want, marks_where(hl), table.concat(notes, " | ")))
  end
end

if g.statusline() ~= "" then
  fail("statusline before any stamp: " .. g.statusline())
end
vim.cmd("3,5GlossatorStamp")
wait_for("stamp", "3,4,5", "GlossatorRead")
-- Rendered as a statusline, the way lualine and 'statusline' use it.
local function rendered()
  local ok, r = pcall(vim.api.nvim_eval_statusline, g.statusline(), {})
  return ok and r.str or ("error: " .. tostring(r))
end
if not vim.wait(5000, function() return rendered():match("^gloss 25%% · repo %d+%%$") ~= nil end, 20) then
  fail("statusline after a stamp: " .. rendered())
end
vim.cmd("8GlossatorComment tighten this")
wait_for("comment", "8", "GlossatorComment")
-- Unsaved edits: two lines above, one inside the stamped range.
vim.api.nvim_buf_set_lines(buf, 0, 0, false, { "new 1", "new 2" })
vim.api.nvim_buf_set_lines(buf, 5, 6, false, { "line 4, edited" })
g.refresh(buf)
wait_for("moved read", "5,7", "GlossatorRead")
wait_for("stale", "6", "GlossatorStale")
wait_for("moved comment", "10", "GlossatorComment")
vim.cmd("write")
vim.api.nvim_win_set_cursor(0, { 10, 0 })
vim.wait(5000, function() return vim.b[buf].glossator and #vim.b[buf].glossator.comments == 1 end, 20)
vim.cmd("GlossatorDone")
wait_for("done", "", "GlossatorComment")
os.exit(0)
