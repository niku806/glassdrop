// Injected into the DeepSeek WebView window.
// Provides the floating Agent v2 panel and auto tool_call detection.
// Tool execution goes through Tauri IPC -> Rust core.

(function(){
  if (!location.hostname.includes('deepseek.com')) return;
  if (window.__dsAgentV2Loaded) return;
  window.__dsAgentV2Loaded = true;

  const CONFIG = {
    delayMinMs: 15000,
    delayMaxMs: 30000,
    rateLimitPerMin: 10,
    sessionCap: 200,
    logMaxEntries: 500
  };

  let isExec = false;
  let lastCmd = '';
  let stopped = false;
  let paused = false;
  let stepCount = 0;
  let startTime = 0;
  let callTimes = [];

  function randDelay() {
    return CONFIG.delayMinMs + Math.random() * (CONFIG.delayMaxMs - CONFIG.delayMinMs);
  }

  function rateOk() {
    const now = Date.now();
    callTimes = callTimes.filter(t => now - t < 60000);
    return callTimes.length < CONFIG.rateLimitPerMin;
  }

  function log(panel, t, color) {
    color = color || '#a6e3a1';
    const area = panel.querySelector('#log-area');
    if (!area) return;
    const el = document.createElement('div');
    el.style.color = color;
    el.style.marginBottom = '3px';
    el.textContent = '[' + new Date().toLocaleTimeString() + '] ' + t;
    area.appendChild(el);
    while (area.children.length > CONFIG.logMaxEntries) area.removeChild(area.firstChild);
    area.scrollTop = area.scrollHeight;
  }

  function extract() {
    const blocks = document.querySelectorAll('pre');
    for (let i = blocks.length - 1; i >= 0; i--) {
      const text = (blocks[i].textContent || '').trim();
      if (text.indexOf('"name"') < 0 || text.indexOf('"args"') < 0) continue;
      const start = text.indexOf('{'), end = text.lastIndexOf('}');
      if (start === -1 || end === -1) continue;
      const js = text.substring(start, end + 1);
      try {
        const parsed = JSON.parse(js);
        const nm = parsed.name || parsed.tool;
        if (!nm || !parsed.args) continue;
        if (nm === 'mcp_call') {
          const mc = parsed.args;
          if (mc.tool && mc.args !== undefined) {
            return { name: mc.tool, args: mc.args, mcp: true, server: mc.server };
          }
        }
        return { name: nm, args: parsed.args, mcp: parsed._mcp || false, server: parsed.server };
      } catch (e) {}
    }
    return null;
  }

  async function invokeRust(cmd, payload) {
    if (window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke) {
      return await window.__TAURI_INTERNALS__.invoke(cmd, payload);
    }
    if (window.__TAURI__ && window.__TAURI__.core) {
      return await window.__TAURI__.core.invoke(cmd, payload);
    }
    throw new Error('Tauri IPC not available in this webview');
  }

  function send(panel, txt) {
    const msg = panel.querySelector('#m');
    if (msg) { msg.textContent = 'Typing...'; msg.style.color = '#f9e2af'; }
    log(panel, 'Waiting ' + Math.round(randDelay()/1000) + 's before sending...', '#f9e2af');
    setTimeout(function(){
      const ta = document.querySelector('textarea') || document.querySelector('div[contenteditable="true"]');
      if (!ta) { log(panel, 'Input box not found!', '#f38ba8'); return; }
      if (ta.tagName === 'TEXTAREA') {
        Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value').set.call(ta, txt);
        ta.dispatchEvent(new Event('input', { bubbles: true }));
      } else {
        ta.innerText = txt;
        ta.dispatchEvent(new Event('input', { bubbles: true }));
      }
      const humanDelay = 1000 + Math.random() * 2000;
      setTimeout(function(){
        ta.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', code: 'Enter', keyCode: 13, bubbles: true }));
      }, humanDelay);
    }, randDelay());
  }

  async function execTool(panel, payload) {
    if (stopped) { log(panel, 'Stopped. Skipping ' + payload.name, '#f9e2af'); isExec = false; return; }
    if (paused) { log(panel, 'Paused. Skipping ' + payload.name, '#f9e2af'); isExec = false; return; }
    if (!rateOk()) {
      log(panel, 'Rate limit hit, waiting 60s...', '#f9e2af');
      await new Promise(r => setTimeout(r, 60000));
    }
    if (stepCount >= CONFIG.sessionCap) {
      log(panel, 'Session cap reached (' + CONFIG.sessionCap + '). Pausing.', '#f38ba8');
      paused = true;
      isExec = false;
      return;
    }

    isExec = true;
    stepCount++;
    callTimes.push(Date.now());
    if (!startTime) startTime = Date.now();
    const msg = panel.querySelector('#m');
    if (msg) { msg.textContent = 'Running...'; msg.style.color = '#f9e2af'; }
    log(panel, 'Executing: ' + payload.name, '#f9e2af');

    try {
      let r;
      if (payload.mcp) {
        r = await invokeRust('run_mcp_tool', { tool: payload.name, args: payload.args, server: payload.server || null });
      } else {
        r = await invokeRust('run_core_tool', { tool: payload.name, args: payload.args });
      }
      const out = (r && r.stdout) || '';
      const isErr = r && r.exitCode !== 0;
      if (isErr) {
        log(panel, 'Failed: ' + ((r && r.stderr) || out), '#f38ba8');
        send(panel, '[TOOL RESULT: ' + payload.name + ' | ERROR]\n' + ((r && r.stderr) || out) + '\n[END TOOL RESULT]');
      } else {
        log(panel, 'Success.', '#a6e3a1');
        send(panel, '[TOOL RESULT: ' + payload.name + ' | SUCCESS]\n' + out + '\n[END TOOL RESULT]\n\nContinue with the next step.');
      }
    } catch (e) {
      log(panel, 'IPC error: ' + e, '#f38ba8');
    }
    setTimeout(function(){ isExec = false; if (msg) { msg.textContent = 'Ready'; msg.style.color = '#a6e3a1'; } }, 4000);
  }

  function auto(panel) {
    if (isExec || paused || stopped) return;
    const c = extract();
    if (c && JSON.stringify(c) !== lastCmd) {
      lastCmd = JSON.stringify(c);
      const msg = panel.querySelector('#m');
      if (msg) { msg.textContent = 'Detected!'; msg.style.color = '#89b4fa'; }
      log(panel, 'Detected: ' + c.name, '#89b4fa');
      execTool(panel, c);
    }
  }

  function buildPanel() {
    const p = document.createElement('div');
    p.id = 'ds-agent-panel-v2';
    const saved = (function(){ try { return JSON.parse(localStorage.getItem('ds-agent-panel-v2-rect') || 'null'); } catch(e){ return null; } })();
    const rect = saved || { left: Math.max(20, window.innerWidth - 360), top: Math.max(60, Math.round(window.innerHeight * 0.1)), width: 340, height: 540 };
    const MIN_W = 300, MIN_H = 360;
    p.style.cssText = 'position:fixed;left:' + rect.left + 'px;top:' + rect.top + 'px;z-index:2147483647;background:#1e1e2e;color:#fff;border-radius:8px;font-size:12px;width:' + rect.width + 'px;height:' + rect.height + 'px;border:2px solid #89b4fa;box-shadow:0 4px 15px rgba(0,0,0,.8);display:flex;flex-direction:column;min-width:' + MIN_W + 'px;min-height:' + MIN_H + 'px;';
    p.innerHTML = [
      '<div id="ds-header" style="padding:10px;background:#313244;border-radius:8px 8px 0 0;display:flex;justify-content:space-between;align-items:center;cursor:move;user-select:none;flex-shrink:0"><b style="color:#89b4fa;font-family:monospace">Agent v2 (Rust)</b><span id="s" style="color:#f38ba8;font-size:10px;font-family:monospace">Checking...</span></div>',
      '<div id="log-area" style="flex:1;overflow-y:auto;background:#11111b;padding:8px;font-family:monospace;font-size:11px;border-bottom:1px solid #313244;word-break:break-all;color:#cdd6f4"><div style="color:#a6e3a1">[SYS] loaded.</div></div>',
      '<div style="padding:8px;font-family:monospace;display:flex;flex-direction:column;gap:6px;flex-shrink:0"><div id="m" style="color:#a6e3a1;font-weight:bold">Ready</div><div style="display:flex;gap:4px"><button id="setup" style="flex:1;padding:6px;background:#89b4fa;color:#1e1e2e;border:none;border-radius:4px;cursor:pointer;font-weight:bold;font-size:11px">Prompt</button><button id="tools" style="flex:1;padding:6px;background:#a6e3a1;color:#1e1e2e;border:none;border-radius:4px;cursor:pointer;font-weight:bold;font-size:11px">MCP</button><button id="reload" style="flex:1;padding:6px;background:#cba6f7;color:#1e1e2e;border:none;border-radius:4px;cursor:pointer;font-weight:bold;font-size:11px">Reload</button></div><div style="display:flex;gap:4px"><button id="pause" style="flex:1;padding:6px;background:#a6e3a1;color:#1e1e2e;border:none;border-radius:4px;cursor:pointer;font-weight:bold;font-size:11px">Pause: OFF</button><button id="stop" style="flex:1;padding:6px;background:#f9e2af;color:#1e1e2e;border:none;border-radius:4px;cursor:pointer;font-weight:bold;font-size:11px">Stop</button></div><div id="stats" style="color:#6c7086;font-size:10px">Steps: 0 | Time: 0s</div></div>',
      '<div id="ds-resize" style="position:absolute;right:0;bottom:0;width:18px;height:18px;cursor:nwse-resize;background:linear-gradient(135deg,transparent 50%,#89b4fa 50%);border-radius:0 0 6px 0"></div>'
    ].join('');
    document.body.appendChild(p);

    function saveRect() {
      const r = p.getBoundingClientRect();
      try { localStorage.setItem('ds-agent-panel-v2-rect', JSON.stringify({ left: Math.round(r.left), top: Math.round(r.top), width: Math.round(r.width), height: Math.round(r.height) })); } catch(e){}
    }

    const header = p.querySelector('#ds-header');
    let dragging = false, dragOffX = 0, dragOffY = 0;
    header.addEventListener('mousedown', function(e){
      if (e.target.closest('button')) return;
      dragging = true;
      const r = p.getBoundingClientRect();
      dragOffX = e.clientX - r.left;
      dragOffY = e.clientY - r.top;
      e.preventDefault();
    });
    document.addEventListener('mousemove', function(e){
      if (!dragging) return;
      let left = e.clientX - dragOffX;
      let top = e.clientY - dragOffY;
      left = Math.max(0, Math.min(left, window.innerWidth - p.offsetWidth));
      top = Math.max(0, Math.min(top, window.innerHeight - 40));
      p.style.left = left + 'px';
      p.style.top = top + 'px';
    });
    document.addEventListener('mouseup', function(){ if (dragging) { dragging = false; saveRect(); } });

    const resizer = p.querySelector('#ds-resize');
    let resizing = false, startX = 0, startY = 0, startW = 0, startH = 0;
    resizer.addEventListener('mousedown', function(e){
      resizing = true;
      startX = e.clientX; startY = e.clientY;
      startW = p.offsetWidth; startH = p.offsetHeight;
      e.preventDefault(); e.stopPropagation();
    });
    document.addEventListener('mousemove', function(e){
      if (!resizing) return;
      let w = startW + (e.clientX - startX);
      let h = startH + (e.clientY - startY);
      w = Math.max(MIN_W, Math.min(w, window.innerWidth - p.offsetLeft));
      h = Math.max(MIN_H, Math.min(h, window.innerHeight - p.offsetTop));
      p.style.width = w + 'px';
      p.style.height = h + 'px';
    });
    document.addEventListener('mouseup', function(){ if (resizing) { resizing = false; saveRect(); } });

    window.addEventListener('resize', function(){
      const r = p.getBoundingClientRect();
      if (r.left + r.width > window.innerWidth) p.style.left = Math.max(0, window.innerWidth - r.width) + 'px';
      if (r.top + r.height > window.innerHeight) p.style.top = Math.max(0, window.innerHeight - 60) + 'px';
    });

    return p;
  }

  const PROMPT = 'You are DeepSeek Agent v2. Reply ONLY with a fenced tool_call JSON block, no text outside.\nPLANNING FIRST: For ANY multi-step or non-trivial task, you MUST first call mcp_call tool=sequentialthinking server=thinking to plan.\nCORE TOOLS (34): read_file, write_file, append_file, replace_in_file, patch_file, delete_file, move_file, copy_file, file_info, list_directory, create_directory, search_files, grep_files, count_lines, disk_usage, find_duplicates, read_json, write_json, read_csv, write_csv, http_request, download_file, run_command, run_background, kill_process, list_processes, system_info, hash_file, diff_text, base64_encode, base64_decode, zip, unzip, screenshot_url.\nMCP FORMAT: {name:mcp_call,args:{tool,args,server}}\nRULES: ONE tool per reply. Valid JSON. Single quotes in shell. Plain prose only when done.\nSay System ready.';

  function setupPanel(p) {
    const msg = p.querySelector('#m');
    const statsEl = p.querySelector('#stats');

    setInterval(function(){
      const el = startTime ? Math.floor((Date.now() - startTime) / 1000) : 0;
      if (statsEl) statsEl.textContent = 'Steps: ' + stepCount + ' | Time: ' + el + 's';
    }, 1000);

    p.querySelector('#setup').onclick = function(){ log(p, 'Injecting prompt...', '#89b4fa'); send(p, PROMPT); if (msg) { msg.textContent = 'Prompt sent!'; msg.style.color = '#a6e3a1'; } };
    p.querySelector('#tools').onclick = async function(){
      log(p, 'Fetching MCP tools...', '#89b4fa');
      try {
        const r = await invokeRust('mcp_tool_list', {});
        const list = (r && r.tools) || [];
        log(p, 'Total MCP tools: ' + list.length, '#a6e3a1');
        const by = {};
        list.forEach(t => { (by[t._server] = by[t._server] || []).push(t.name); });
        Object.keys(by).forEach(s => log(p, '  ' + s + ': ' + by[s].length, '#f9e2af'));
      } catch (e) { log(p, 'MCP fetch failed: ' + e, '#f38ba8'); }
    };
    p.querySelector('#reload').onclick = async function(){
      log(p, 'Reloading MCP...', '#cba6f7');
      try {
        const r = await invokeRust('mcp_reload', { configPath: 'backend-v2/mcp-config.json' });
        log(p, 'Reloaded: ' + ((r && r.tools) || []).length + ' tools', '#a6e3a1');
      } catch (e) { log(p, 'Reload failed: ' + e, '#f38ba8'); }
    };
    p.querySelector('#pause').onclick = function(){
      paused = !paused;
      this.textContent = 'Pause: ' + (paused ? 'ON' : 'OFF');
      log(p, 'Pause: ' + (paused ? 'ON' : 'OFF'), '#89b4fa');
    };
    p.querySelector('#stop').onclick = function(){
      stopped = true; isExec = false;
      if (msg) { msg.textContent = 'Stopped'; msg.style.color = '#f38ba8'; }
      log(p, 'STOPPED by user.', '#f38ba8');
    };

    let debounce = null;
    const observer = new MutationObserver(function(){
      if (debounce) return;
      debounce = setTimeout(function(){ debounce = null; auto(p); }, 1500);
    });
    observer.observe(document.body, { childList: true, subtree: true });
  }

  function ensurePanel() {
    if (!document.getElementById('ds-agent-panel-v2') && document.body) {
      const p = buildPanel();
      setupPanel(p);
    }
  }
  setInterval(ensurePanel, 2000);
  ensurePanel();
})();
