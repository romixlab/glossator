-- glossator for Neovim: stamp selected lines as proofread, comment on them, and see what was read.
-- A thin front end over the `glossator` command; every state lives in its files, none here.

local M = {}

local ns = vim.api.nvim_create_namespace("glossator")

M.config = {
  -- The glossator binary.
  cmd = "glossator",
  -- Prefix of the default keymaps; false for none.
  prefix = "<leader>v",
  -- Sign column marks.
  signs = { read = "▎", stale = "▎", comment = "▍" },
  -- Show open comments' text at the end of their first line.
  virtual_text = true,
  -- Redraw marks this long after the last change while typing.
  debounce_ms = 400,
  -- Statusline label; the statusline shows only in repositories that use glossator.
  status_label = "gloss",
  -- Recompute the repository's coverage for the statusline at most this often (a stamp forces it).
  repo_refresh_ms = 30000,
  -- Keys to the next and previous page of the book (zensical.toml's nav), as the site's buttons; false for none.
  book_keys = { next = "]p", prev = "[p" },
  -- How long to wait for a preview this plugin started to answer before opening the published site instead.
  preview_wait_ms = 60000,
  -- How often to look whether a starting preview answers.
  preview_poll_ms = 500,
}

-- Local previews this Neovim started, by repository root; each is stopped when Neovim exits.
local previews = {}

-- Repository coverage by root, from `glossator status --json`: { at = ms, read_percent = n }.
local repos = {}

-- Whether a repository uses glossator: it holds stamps or trusted keys.
local function repo_in_use(root)
  return vim.uv.fs_stat(root .. "/.glossator") ~= nil
end

local function set_highlights()
  local set = function(name, link)
    vim.api.nvim_set_hl(0, name, { link = link, default = true })
  end
  set("GlossatorRead", "DiagnosticOk")
  set("GlossatorStale", "DiagnosticWarn")
  set("GlossatorComment", "DiagnosticInfo")
  set("GlossatorCommentText", "DiagnosticVirtualTextInfo")
end

local function notify(msg, level)
  vim.notify(msg, level or vim.log.levels.INFO, { title = "glossator" })
end

-- The file of a buffer when it is a real file inside a git repository, else nil.
local function file_of(buf)
  if vim.bo[buf].buftype ~= "" then
    return nil
  end
  local name = vim.api.nvim_buf_get_name(buf)
  if name == "" or vim.fn.filereadable(name) == 0 then
    return nil
  end
  if not vim.fs.root(name, ".git") then
    return nil
  end
  return name
end

-- Runs glossator with `args`; `done(stdout)` on success, a notification with its error otherwise.
local function run(args, opts, done)
  local cmd = { M.config.cmd, "--color", "never" }
  vim.list_extend(cmd, args)
  local ok, err = pcall(vim.system, cmd, { text = true, stdin = opts.stdin, cwd = opts.cwd }, vim.schedule_wrap(function(res)
    if res.code ~= 0 then
      if not opts.quiet then
        local msg = vim.trim(res.stderr ~= "" and res.stderr or res.stdout)
        notify(msg ~= "" and msg or ("glossator exited with " .. res.code), vim.log.levels.ERROR)
      end
      return
    end
    done(res.stdout)
  end))
  if not ok and not opts.quiet then
    notify("cannot run " .. M.config.cmd .. ": " .. tostring(err), vim.log.levels.ERROR)
  end
end

local function draw(buf, marks)
  if not vim.api.nvim_buf_is_valid(buf) then
    return
  end
  vim.api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  local count = vim.api.nvim_buf_line_count(buf)
  local function sign(line, text, hl, extra)
    if line < 1 or line > count then
      return
    end
    local opts = vim.tbl_extend("force", { sign_text = text, sign_hl_group = hl, priority = 5 }, extra or {})
    vim.api.nvim_buf_set_extmark(buf, ns, line - 1, 0, opts)
  end
  for _, run_ in ipairs(marks.read) do
    for l = run_[1], run_[2] do
      sign(l, M.config.signs.read, "GlossatorRead")
    end
  end
  for _, run_ in ipairs(marks.stale) do
    for l = run_[1], run_[2] do
      sign(l, M.config.signs.stale, "GlossatorStale")
    end
  end
  for _, c in ipairs(marks.comments) do
    if not c.done and c.span ~= vim.NIL then
      local extra = { priority = 7 }
      if M.config.virtual_text then
        local text = c.text:gsub("\n.*", "")
        if c.changed then
          text = text .. " (changed since)"
        end
        extra.virt_text = { { "  " .. text, "GlossatorCommentText" } }
      end
      sign(c.span[1], M.config.signs.comment, "GlossatorComment", extra)
      for l = c.span[1] + 1, c.span[2] do
        sign(l, M.config.signs.comment, "GlossatorComment", { priority = 7 })
      end
    end
  end
  vim.b[buf].glossator = marks
end

-- Recomputes the coverage of a repository for the statusline, unless it is fresh; `force` after a stamp.
local function refresh_repo(root, force)
  local r = repos[root]
  local now = vim.uv.now()
  if r and not force and now - r.at < M.config.repo_refresh_ms then
    return
  end
  repos[root] = vim.tbl_extend("force", r or {}, { at = now })
  run({ "status", "--json" }, { cwd = root, quiet = true }, function(out)
    local ok, s = pcall(vim.json.decode, out)
    if ok then
      repos[root].read_percent = s.read_percent
      vim.cmd.redrawstatus()
    end
  end)
end

--- Redraws the marks of a buffer from its current text, saved or not.
function M.refresh(buf)
  buf = buf or vim.api.nvim_get_current_buf()
  local file = file_of(buf)
  if not file then
    return
  end
  local text = table.concat(vim.api.nvim_buf_get_lines(buf, 0, -1, false), "\n") .. "\n"
  run({ "marks", file, "--stdin" }, { stdin = text, cwd = vim.fs.dirname(file), quiet = true }, function(out)
    local ok, marks = pcall(vim.json.decode, out)
    if ok then
      draw(buf, marks)
      local root = vim.fs.root(file, ".git")
      vim.b[buf].glossator_root = root
      if root and repo_in_use(root) then
        refresh_repo(root, false)
      end
    end
  end)
end

-- The current file and a line range, or nil after telling why not.
local function target(first, last)
  local buf = vim.api.nvim_get_current_buf()
  local file = file_of(buf)
  if not file then
    notify("not a file in a git repository", vim.log.levels.WARN)
    return nil
  end
  if vim.bo[buf].modified then
    notify("save the file first: stamps and comments anchor to the saved text", vim.log.levels.WARN)
    return nil
  end
  return buf, file, string.format("%d-%d", first, last)
end

--- Stamps lines `first..last` of the current file as proofread.
function M.stamp(first, last)
  local buf, file, lines = target(first, last)
  if not buf then
    return
  end
  run({ "stamp", file, lines }, { cwd = vim.fs.dirname(file) }, function(out)
    notify(vim.trim(out))
    M.refresh(buf)
    local root = vim.fs.root(file, ".git")
    if root then
      refresh_repo(root, true)
    end
  end)
end

--- Comments on lines `first..last` of the current file; asks for the text when `text` is empty.
function M.comment(first, last, text)
  local buf, file, lines = target(first, last)
  if not buf then
    return
  end
  local function add(t)
    if not t or vim.trim(t) == "" then
      return
    end
    run({ "comment", "add", file, lines, t }, { cwd = vim.fs.dirname(file) }, function(out)
      notify(vim.trim(out))
      M.refresh(buf)
    end)
  end
  if text and text ~= "" then
    add(text)
  else
    vim.ui.input({ prompt = string.format("Comment on %s: ", lines) }, add)
  end
end

--- Marks the open comment under the cursor done; asks which when several cover the line.
function M.done()
  local buf = vim.api.nvim_get_current_buf()
  local marks = vim.b[buf].glossator
  local line = vim.api.nvim_win_get_cursor(0)[1]
  local here = {}
  for _, c in ipairs(marks and marks.comments or {}) do
    if not c.done and c.span ~= vim.NIL and c.span[1] <= line and line <= c.span[2] then
      table.insert(here, c)
    end
  end
  local function finish(c)
    if not c then
      return
    end
    run({ "comment", "done", c.id }, { cwd = vim.fs.dirname(vim.api.nvim_buf_get_name(buf)) }, function(out)
      notify(vim.trim(out))
      M.refresh(buf)
    end)
  end
  if #here == 0 then
    notify("no open comment on this line", vim.log.levels.WARN)
  elseif #here == 1 then
    finish(here[1])
  else
    vim.ui.select(here, { prompt = "Which comment is done?", format_item = function(c) return c.text end }, finish)
  end
end

--- Puts the open comments of the current repository in the quickfix list.
function M.comments()
  local file = file_of(vim.api.nvim_get_current_buf())
  local root = vim.fs.root(file or vim.fn.getcwd(), ".git")
  if not root then
    notify("not in a git repository", vim.log.levels.WARN)
    return
  end
  run({ "comment", "ls", "--json" }, { cwd = root }, function(out)
    local items = {}
    for _, c in ipairs(vim.json.decode(out)) do
      local lnum = c.span ~= vim.NIL and c.span[1] or 1
      local text = c.text
      if c.span == vim.NIL then
        text = text .. " (its lines are gone)"
      elseif c.changed then
        text = text .. " (changed since)"
      end
      table.insert(items, { filename = root .. "/" .. c.path, lnum = lnum, text = c.id .. " " .. text })
    end
    vim.fn.setqflist({}, " ", { title = "glossator comments", items = items })
    if #items == 0 then
      notify("no open comments")
    else
      vim.cmd("copen")
    end
  end)
end

--- Shows the coverage of the current file and repository; with `table`, the full `glossator status` in a split.
-- The repository of the current buffer, or of the working directory; nil after telling why not.
local function current_root()
  local root = vim.fs.root(file_of(0) or vim.fn.getcwd(), ".git")
  if not root then
    notify("not in a git repository", vim.log.levels.WARN)
  end
  return root
end

-- Opens the output of `glossator ARGS` in a scratch split named `name`.
local function show(root, args, name)
  run(args, { cwd = root }, function(out)
    vim.cmd("botright new")
    local b = vim.api.nvim_get_current_buf()
    vim.bo[b].buftype, vim.bo[b].bufhidden, vim.bo[b].swapfile = "nofile", "wipe", false
    vim.api.nvim_buf_set_lines(b, 0, -1, false, vim.split(vim.trim(out), "\n"))
    vim.bo[b].modifiable = false
    vim.api.nvim_buf_set_name(b, name)
  end)
end

function M.status(table_)
  local buf = vim.api.nvim_get_current_buf()
  local root = current_root()
  if not root then
    return
  end
  if table_ then
    show(root, { "status" }, "glossator status")
    return
  end
  run({ "status", "--json" }, { cwd = root }, function(out)
    local s = vim.json.decode(out)
    local msg = string.format("repository: %.0f%% read (%d of %d lines, %d stale)", s.read_percent, s.total.read, s.total.lines, s.total.stale)
    local m = vim.b[buf].glossator
    if m then
      local f = m.summary
      local pct = f.lines == 0 and 100 or f.read * 100 / f.lines
      msg = string.format("this file: %.0f%% read (%d unread, %d stale) · %s", pct, f.unread, f.stale, msg)
    end
    notify(msg)
  end)
end

--- Opens a page of the book (zensical.toml's nav) from the current file: `step` is "next" or "prev", as the
--- site's buttons, or "unread" for the next page with lines left to review.
function M.book(step)
  local file = file_of(0)
  if not file and step ~= "unread" then
    notify("not a file in a git repository", vim.log.levels.WARN)
    return
  end
  local root = current_root()
  if not root then
    return
  end
  run({ "book", step, file or root }, { cwd = root }, function(out)
    vim.cmd.edit(vim.fn.fnameescape(root .. "/" .. vim.trim(out)))
  end)
end

-- Opens `url` in the browser.
local function browse(url)
  vim.ui.open(url)
  notify("opened " .. url)
end

-- Starts the preview command of `root` in a process group of its own, so stopping it stops what it started.
local function start_preview(root, cmd)
  notify("starting the preview: " .. table.concat(cmd, " "))
  local ok, job = pcall(vim.system, cmd, { cwd = root, detach = true, stdout = false, stderr = false })
  if not ok then
    notify("preview did not start: " .. tostring(job), vim.log.levels.ERROR)
    return false
  end
  previews[root] = job
  return true
end

-- Asks for the page's addresses until the preview answers or `deadline` (ms of the loop clock) passes.
local function open_when_served(root, args, deadline)
  run(args, { cwd = root }, function(out)
    local u = vim.json.decode(out, { luanil = { object = true } })
    if u.served then
      browse(u["local"])
    elseif vim.uv.now() < deadline then
      vim.defer_fn(function() open_when_served(root, args, deadline) end, M.config.preview_poll_ms)
    else
      notify("the preview did not answer in time", vim.log.levels.WARN)
      if u.site then
        browse(u.site)
      end
    end
  end)
end

--- Opens the current page in the browser at the heading above the cursor. `where` "site" opens the published
--- site. "local" opens the local preview, after starting it when glossator's settings name a preview command for
--- this repository; without one, the site.
function M.open(where)
  local file = file_of(0)
  if not file then
    notify("not a file in a git repository", vim.log.levels.WARN)
    return
  end
  local root = vim.fs.root(file, ".git")
  local line = vim.api.nvim_win_get_cursor(0)[1]
  local args = { "book", "url", file, "--line", tostring(line), "--json" }
  run(args, { cwd = root }, function(out)
    local u = vim.json.decode(out, { luanil = { object = true } })
    if where == "site" then
      if u.site then
        browse(u.site)
      else
        notify("no published site: zensical.toml has no site_url", vim.log.levels.WARN)
      end
    elseif u.served then
      browse(u["local"])
    elseif previews[root] or (u.preview and start_preview(root, u.preview)) then
      open_when_served(root, args, vim.uv.now() + M.config.preview_wait_ms)
    else
      browse(u.site or u["local"])
    end
  end)
end

-- Stops the previews this Neovim started, with everything they started.
local function stop_previews()
  for root, job in pairs(previews) do
    pcall(vim.uv.kill, -job.pid, "sigterm")
    previews[root] = nil
  end
end

--- Coverage of the book's pages in reading order, in a split.
function M.book_status()
  local root = current_root()
  if root then
    show(root, { "status", "--book" }, "glossator book")
  end
end

--- Coverage text for a statusline, "gloss 42% · 3 stale · 1 comment · repo 8%" with `%` escaped; "" where glossator is not used.
function M.statusline()
  local m, root = vim.b.glossator, vim.b.glossator_root
  if not m or not root then
    return ""
  end
  local open = 0
  for _, c in ipairs(m.comments) do
    if not c.done then
      open = open + 1
    end
  end
  if open == 0 and not repo_in_use(root) then
    return ""
  end
  local f = m.summary
  local parts = { f.lines == 0 and "-" or string.format("%.0f%%", f.read * 100 / f.lines) }
  if f.stale > 0 then
    table.insert(parts, f.stale .. " stale")
  end
  if open > 0 then
    table.insert(parts, open == 1 and "1 comment" or (open .. " comments"))
  end
  local r = repos[root]
  if r and r.read_percent then
    table.insert(parts, string.format("repo %.0f%%", r.read_percent))
  end
  -- `%` starts a statusline item: escaped, or the statusline refuses the text (E539)
  local text = (M.config.status_label .. " " .. table.concat(parts, " · ")):gsub("%%", "%%%%")
  return text
end

--- A lualine component showing [`M.statusline`], hidden where glossator is not used.
function M.lualine()
  return {
    M.statusline,
    cond = function()
      return M.statusline() ~= ""
    end,
  }
end

local function commands()
  local cmd = vim.api.nvim_create_user_command
  cmd("GlossatorStamp", function(o) M.stamp(o.line1, o.line2) end, { range = true, desc = "Stamp lines as proofread" })
  cmd("GlossatorComment", function(o) M.comment(o.line1, o.line2, o.args) end, { range = true, nargs = "*", desc = "Comment on lines" })
  cmd("GlossatorDone", M.done, { desc = "Mark the comment under the cursor done" })
  cmd("GlossatorComments", M.comments, { desc = "Open comments in the quickfix list" })
  cmd("GlossatorStatus", function(o) M.status(o.bang) end, { bang = true, desc = "Coverage; ! for the full table" })
  cmd("GlossatorNext", function() M.book("next") end, { desc = "Next page of the book" })
  cmd("GlossatorPrev", function() M.book("prev") end, { desc = "Previous page of the book" })
  cmd("GlossatorUnread", function() M.book("unread") end, { desc = "Next page of the book left to review" })
  cmd("GlossatorOpen", function(o) M.open(o.bang and "local" or "site") end, { bang = true, desc = "Open the page on the site at the cursor's heading; ! on the local preview" })
  cmd("GlossatorBook", M.book_status, { desc = "Coverage of the book in reading order" })
  cmd("GlossatorRefresh", function() M.refresh() end, { desc = "Redraw review marks" })
end

local function keymaps()
  local map = vim.keymap.set
  local keys = M.config.book_keys
  if keys then
    if keys.next then
      map("n", keys.next, "<cmd>GlossatorNext<CR>", { desc = "Next page of the book" })
    end
    if keys.prev then
      map("n", keys.prev, "<cmd>GlossatorPrev<CR>", { desc = "Previous page of the book" })
    end
  end
  local p = M.config.prefix
  if not p then
    return
  end
  map("x", p .. "s", ":GlossatorStamp<CR>", { silent = true, desc = "Stamp selection as proofread" })
  map("x", p .. "c", ":GlossatorComment<CR>", { silent = true, desc = "Comment on selection" })
  map("n", p .. "s", "<cmd>GlossatorStamp<CR>", { desc = "Stamp line as proofread" })
  map("n", p .. "c", "<cmd>GlossatorComment<CR>", { desc = "Comment on line" })
  map("n", p .. "d", "<cmd>GlossatorDone<CR>", { desc = "Comment under cursor done" })
  map("n", p .. "l", "<cmd>GlossatorComments<CR>", { desc = "Open comments (quickfix)" })
  map("n", p .. "v", "<cmd>GlossatorStatus<CR>", { desc = "Review coverage" })
  map("n", p .. "V", "<cmd>GlossatorStatus!<CR>", { desc = "Review coverage table" })
  map("n", p .. "n", "<cmd>GlossatorUnread<CR>", { desc = "Next page left to review" })
  map("n", p .. "b", "<cmd>GlossatorBook<CR>", { desc = "Book coverage in reading order" })
  map("n", p .. "o", "<cmd>GlossatorOpen<CR>", { desc = "Open page on the published site" })
  map("n", p .. "O", "<cmd>GlossatorOpen!<CR>", { desc = "Open page on the local preview" })
  local ok, wk = pcall(require, "which-key")
  if ok and wk.add then
    wk.add({ { p, group = "glossator", mode = { "n", "x" } } })
  end
end

local function autocmds()
  local group = vim.api.nvim_create_augroup("glossator", { clear = true })
  vim.api.nvim_create_autocmd("VimLeavePre", { group = group, callback = stop_previews })
  vim.api.nvim_create_autocmd({ "BufReadPost", "BufWritePost", "BufEnter" }, {
    group = group,
    callback = function(ev) M.refresh(ev.buf) end,
  })
  local timers = {}
  vim.api.nvim_create_autocmd({ "TextChanged", "InsertLeave" }, {
    group = group,
    callback = function(ev)
      local t = timers[ev.buf]
      if t then
        t:stop()
      else
        t = vim.uv.new_timer()
        timers[ev.buf] = t
      end
      t:start(M.config.debounce_ms, 0, vim.schedule_wrap(function() M.refresh(ev.buf) end))
    end,
  })
  vim.api.nvim_create_autocmd("BufWipeout", {
    group = group,
    callback = function(ev)
      if timers[ev.buf] then
        timers[ev.buf]:close()
        timers[ev.buf] = nil
      end
    end,
  })
  vim.api.nvim_create_autocmd("ColorScheme", { group = group, callback = set_highlights })
end

function M.setup(opts)
  M.config = vim.tbl_deep_extend("force", M.config, opts or {})
  set_highlights()
  commands()
  keymaps()
  autocmds()
end

return M
