/* ==========================================================================
   GraphCraft Studio — embedded web app
   No build step. No dependencies. Runs over file:// with an in-memory mock,
   or same-origin against graphcraft-studio's HTTP API.
   ========================================================================== */

(function () {
  'use strict';

  /* ======================================================================
     Section 1 — DOM, format and small utilities
     ====================================================================== */

  const SVG_NS = 'http://www.w3.org/2000/svg';
  const $ = (sel, root) => (root || document).querySelector(sel);
  const $$ = (sel, root) => Array.from((root || document).querySelectorAll(sel));

  function el(tag, props, ...children) {
    const node = document.createElement(tag);
    if (props != null && (typeof props !== 'object' || props instanceof Node || Array.isArray(props))) {
      children.unshift(props);
      props = null;
    }
    if (props) applyProps(node, props);
    append(node, children);
    return node;
  }

  function svgEl(tag, props, ...children) {
    const node = document.createElementNS(SVG_NS, tag);
    if (props) {
      for (const [key, value] of Object.entries(props)) {
        if (value == null || value === false) continue;
        if (key === 'class') node.setAttribute('class', value);
        else if (key === 'text') node.textContent = value;
        else node.setAttribute(key, String(value));
      }
    }
    for (const child of children.flat(Infinity)) {
      if (child == null || child === false) continue;
      node.appendChild(child instanceof Node ? child : document.createTextNode(String(child)));
    }
    return node;
  }

  function applyProps(node, props) {
    for (const [key, value] of Object.entries(props)) {
      if (value == null || value === false) continue;
      if (key === 'class' || key === 'className') node.className = value;
      else if (key === 'text') node.textContent = String(value);
      else if (key === 'dataset') Object.assign(node.dataset, value);
      else if (key === 'style' && typeof value === 'object') {
        for (const [prop, styleValue] of Object.entries(value)) {
          if (prop.startsWith('--')) node.style.setProperty(prop, styleValue);
          else node.style[prop] = styleValue;
        }
      }
      else if (key === 'for') node.htmlFor = value;
      else if (key === 'spellcheck' || key === 'draggable') node.setAttribute(key, String(value));
      else if (/^on[A-Z]/.test(key) && typeof value === 'function') {
        node.addEventListener(key.slice(2).toLowerCase(), value);
      } else if (key.startsWith('aria-') || key.startsWith('data-') || key === 'role' || key === 'tabindex') {
        node.setAttribute(key, String(value));
      } else if (key in node) {
        try { node[key] = value; } catch { node.setAttribute(key, value); }
      } else {
        node.setAttribute(key, value);
      }
    }
  }

  function append(parent, ...children) {
    for (const child of children.flat(Infinity)) {
      if (child == null || child === false) continue;
      parent.appendChild(child instanceof Node ? child : document.createTextNode(String(child)));
    }
    return parent;
  }

  function clear(node) {
    while (node.firstChild) node.removeChild(node.firstChild);
    return node;
  }

  function icon(name, cls) {
    const node = document.createElementNS(SVG_NS, 'svg');
    node.setAttribute('class', 'icon' + (cls ? ' ' + cls : ''));
    node.setAttribute('aria-hidden', 'true');
    const use = document.createElementNS(SVG_NS, 'use');
    use.setAttribute('href', '#i-' + name);
    node.appendChild(use);
    return node;
  }

  const numberFmt = new Intl.NumberFormat('en-US');
  const compactFmt = new Intl.NumberFormat('en-US', { notation: 'compact', maximumFractionDigits: 1 });
  const moneyFmt = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD', maximumFractionDigits: 0 });
  const decimalFmt = new Intl.NumberFormat('en-US', { maximumFractionDigits: 2 });

  function fmtInt(n) {
    const num = Number(n);
    return Number.isFinite(num) ? numberFmt.format(num) : '—';
  }
  function plural(count, one, many) {
    const n = Number(count);
    return n === 1 ? one : (many || one + 's');
  }
  function fmtCompact(n) {
    const num = Number(n);
    return Number.isFinite(num) ? compactFmt.format(num) : '—';
  }
  function fmtMoney(n) {
    const num = Number(n);
    return Number.isFinite(num) ? moneyFmt.format(num) : '—';
  }
  function fmtDecimal(n) {
    const num = Number(n);
    return Number.isFinite(num) ? decimalFmt.format(num) : '—';
  }
  function fmtBytes(n) {
    const num = Number(n);
    if (!Number.isFinite(num) || num < 0) return '—';
    if (num < 1024) return num + ' B';
    const units = ['KB', 'MB', 'GB', 'TB'];
    let value = num / 1024;
    let i = 0;
    while (value >= 1024 && i < units.length - 1) { value /= 1024; i++; }
    return (value >= 10 ? value.toFixed(0) : value.toFixed(1)) + ' ' + units[i];
  }
  function fmtMs(ms) {
    if (!Number.isFinite(Number(ms))) return '—';
    const n = Number(ms);
    if (n < 1000) return n + ' ms';
    return (n / 1000).toFixed(n < 10000 ? 2 : 1) + ' s';
  }

  function toMs(ts) {
    if (ts == null || ts === '') return 0;
    if (typeof ts === 'number') return ts < 1e12 ? ts * 1000 : ts;
    const parsed = Date.parse(ts);
    if (Number.isFinite(parsed)) return parsed;
    const numeric = Number(ts);
    return Number.isFinite(numeric) ? (numeric < 1e12 ? numeric * 1000 : numeric) : 0;
  }

  function fmtTime(ts) {
    const ms = toMs(ts);
    if (!ms) return '—';
    const d = new Date(ms);
    return d.toLocaleTimeString('en-US', { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
  }

  function fmtDateTime(ts) {
    const ms = toMs(ts);
    if (!ms) return '—';
    return new Date(ms).toLocaleString('en-US', {
      month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false,
    });
  }

  function relTime(ts) {
    const ms = toMs(ts);
    if (!ms) return '—';
    const diff = Date.now() - ms;
    if (diff < 45000) return 'just now';
    const mins = Math.round(diff / 60000);
    if (mins < 60) return mins + 'm ago';
    const hours = Math.round(mins / 60);
    if (hours < 24) return hours + 'h ago';
    const days = Math.round(hours / 24);
    if (days < 7) return days + 'd ago';
    return new Date(ms).toLocaleDateString('en-US', { month: 'short', day: 'numeric' });
  }

  function greeting() {
    const h = new Date().getHours();
    if (h < 5) return 'Working late';
    if (h < 12) return 'Good morning';
    if (h < 18) return 'Good afternoon';
    return 'Good evening';
  }

  function sleep(ms) { return new Promise((resolve) => setTimeout(resolve, ms)); }
  function uid(prefix) { return (prefix || 'id') + '_' + Date.now().toString(36) + Math.random().toString(36).slice(2, 6); }
  function clone(value) {
    if (value == null) return value;
    if (typeof structuredClone === 'function') {
      try { return structuredClone(value); } catch { /* fall through */ }
    }
    return JSON.parse(JSON.stringify(value));
  }
  function debounce(fn, wait) {
    let timer;
    return function () {
      const args = arguments;
      clearTimeout(timer);
      timer = setTimeout(() => fn.apply(null, args), wait);
    };
  }
  function hashCode(str) {
    let hash = 0;
    for (let i = 0; i < String(str).length; i++) hash = ((hash << 5) - hash + String(str).charCodeAt(i)) | 0;
    return Math.abs(hash);
  }
  function truncate(str, max) {
    const text = String(str == null ? '' : str);
    return text.length > max ? text.slice(0, Math.max(0, max - 1)) + '…' : text;
  }
  function slugify(str) {
    return String(str || '').toLowerCase().trim().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '').slice(0, 48) || 'untitled';
  }
  function csvEscape(value) {
    if (value == null) return '';
    const text = typeof value === 'object' ? JSON.stringify(value) : String(value);
    return /[",\n\r]/.test(text) ? '"' + text.replace(/"/g, '""') + '"' : text;
  }
  function toCsv(columns, rows) {
    const head = columns.map((c) => csvEscape(c.name)).join(',');
    const body = rows.map((row) => row.map(csvEscape).join(',')).join('\n');
    return head + '\n' + body;
  }

  async function copyText(text) {
    try {
      if (navigator.clipboard && window.isSecureContext) {
        await navigator.clipboard.writeText(text);
        return true;
      }
    } catch { /* fall through to legacy path */ }
    const area = el('textarea', { value: text, style: { position: 'fixed', left: '-9999px', top: '0' } });
    document.body.appendChild(area);
    area.focus();
    area.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch { ok = false; }
    area.remove();
    return ok;
  }

  function jsonPreview(value, max) {
    if (value == null) return '';
    let text;
    if (typeof value === 'string') text = value;
    else {
      try { text = JSON.stringify(value, null, 0); } catch { text = String(value); }
    }
    return truncate(text, max || 700);
  }

  function xmlEscape(value) {
    return String(value == null ? '' : value)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&apos;');
  }

  function escapeSelector(value) {
    if (window.CSS && CSS.escape) return CSS.escape(String(value));
    return String(value).replace(/[^a-zA-Z0-9_-]/g, '\\$&');
  }

  function sparklinePath(values, width, height, pad) {
    const w = width || 76;
    const h = height || 26;
    const p = pad == null ? 2 : pad;
    const nums = values.length ? values.map((v) => Number(v) || 0) : [0];
    const max = Math.max.apply(null, nums.concat([1]));
    const min = Math.min.apply(null, nums.concat([0]));
    const range = max - min || 1;
    const step = nums.length > 1 ? (w - p * 2) / (nums.length - 1) : 0;
    const points = nums.map((v, i) => {
      const x = p + step * i;
      const y = h - p - ((v - min) / range) * (h - p * 2);
      return [x, y];
    });
    const line = points.map((pt, i) => (i ? 'L' : 'M') + pt[0].toFixed(1) + ' ' + pt[1].toFixed(1)).join(' ');
    const area = line + ' L ' + (p + step * (nums.length - 1)).toFixed(1) + ' ' + (h - p) + ' L ' + p + ' ' + (h - p) + ' Z';
    return { line, area };
  }

  function makeSkeleton(lines, className) {
    const wrap = el('div', { className: className || '' });
    for (let i = 0; i < lines; i++) {
      append(wrap, el('div', {
        className: 'skeleton skeleton-line',
        style: { width: (45 + ((i * 23) % 45)) + '%' },
      }));
    }
    return wrap;
  }

  function sectionHead(title, sub, actions) {
    return el('div', { className: 'section-head' },
      el('div', {},
        el('div', { className: 'section-title', text: title }),
        sub ? el('div', { className: 'section-sub', text: sub }) : null
      ),
      actions || null
    );
  }

  function emptyState(iconName, title, text, actions) {
    return el('div', { className: 'empty' },
      el('div', { className: 'empty-icon' }, icon(iconName)),
      el('div', { className: 'empty-title', text: title }),
      text ? el('div', { className: 'empty-text', text }) : null,
      actions ? el('div', { className: 'empty-actions' }, actions) : null
    );
  }

  function typeLabel(type) {
    const t = String(type || 'string').toLowerCase();
    if (t === 'bigint' || t === 'int64' || t === 'integer' || t === 'int') return 'long';
    if (t === 'double' || t === 'float64' || t === 'decimal' || t === 'float') return 'double';
    if (t === 'varchar' || t === 'text' || t === 'utf8') return 'string';
    if (t === 'bool') return 'boolean';
    return t;
  }

  function isNumericType(type) {
    const t = typeLabel(type);
    return t === 'long' || t === 'double';
  }

  function cellText(value) {
    if (value == null) return 'null';
    if (typeof value === 'object') {
      try { return JSON.stringify(value); } catch { return String(value); }
    }
    return String(value);
  }

  function normalizeUsage(usage) {
    if (!usage) return null;
    const prompt = usage.prompt_tokens != null ? usage.prompt_tokens : (usage.input_tokens != null ? usage.input_tokens : usage.prompt);
    const completion = usage.completion_tokens != null ? usage.completion_tokens : (usage.output_tokens != null ? usage.output_tokens : usage.completion);
    return {
      prompt: Number(prompt) || 0,
      completion: Number(completion) || 0,
      total: Number(usage.total_tokens) || ((Number(prompt) || 0) + (Number(completion) || 0)),
    };
  }

  /* ======================================================================
     Section 2 — data normalizers (tolerant of wire shape variations)
     ====================================================================== */

  const DEFAULT_PRESETS = [
    { id: 'openai', label: 'OpenAI', kind: 'openai', base_url: 'https://api.openai.com/v1', default_model: 'gpt-4.1-mini', needs_key: true, notes: 'OpenAI hosted models' },
    { id: 'anthropic', label: 'Anthropic', kind: 'anthropic', base_url: 'https://api.anthropic.com/v1', default_model: 'claude-sonnet-4-5', needs_key: true, notes: 'Claude models' },
    { id: 'google', label: 'Google Gemini', kind: 'gemini', base_url: 'https://generativelanguage.googleapis.com/v1beta', default_model: 'gemini-2.5-flash', needs_key: true, notes: 'Gemini API' },
    { id: 'deepseek', label: 'DeepSeek', kind: 'openai_compatible', base_url: 'https://api.deepseek.com/v1', default_model: 'deepseek-chat', needs_key: true, notes: 'OpenAI-compatible' },
    { id: 'openrouter', label: 'OpenRouter', kind: 'openai_compatible', base_url: 'https://openrouter.ai/api/v1', default_model: 'openai/gpt-4.1-mini', needs_key: true, notes: 'Many providers, one key' },
    { id: 'groq', label: 'Groq', kind: 'openai_compatible', base_url: 'https://api.groq.com/openai/v1', default_model: 'llama-3.3-70b-versatile', needs_key: true, notes: 'Fast inference' },
    { id: 'mistral', label: 'Mistral', kind: 'openai_compatible', base_url: 'https://api.mistral.ai/v1', default_model: 'mistral-large-latest', needs_key: true, notes: 'Mistral AI' },
    { id: 'together', label: 'Together', kind: 'openai_compatible', base_url: 'https://api.together.xyz/v1', default_model: 'meta-llama/Llama-3.3-70B-Instruct-Turbo', needs_key: true, notes: 'Open models' },
    { id: 'xai', label: 'xAI', kind: 'openai_compatible', base_url: 'https://api.x.ai/v1', default_model: 'grok-3-mini', needs_key: true, notes: 'Grok models' },
    { id: 'ollama', label: 'Ollama', kind: 'openai_compatible', base_url: 'http://127.0.0.1:11434/v1', default_model: 'llama3.2', needs_key: false, notes: 'Runs on this machine' },
    { id: 'lmstudio', label: 'LM Studio', kind: 'openai_compatible', base_url: 'http://127.0.0.1:1234/v1', default_model: 'local-model', needs_key: false, notes: 'Local OpenAI endpoint' },
    { id: 'custom', label: 'Custom', kind: 'openai_compatible', base_url: 'http://127.0.0.1:8000/v1', default_model: 'custom-model', needs_key: false, notes: 'Any OpenAI-compatible URL' },
  ];

  const SUGGESTIONS = [
    'Build a daily revenue pipeline from sales',
    'Which region grew fastest last quarter?',
    'Add a bar chart of revenue by region to the report',
    'Profile the live_orders stream and show pending events',
    'Create a table for campaign spend and load sample rows',
    'Explain the sales schema and suggest a useful aggregate',
  ];

  const KIND_META = {
    source: { label: 'Source', icon: 'database', color: '#4cc9f0', description: 'Read a lakehouse table' },
    filter: { label: 'Filter', icon: 'filter', color: '#f4b740', description: 'Keep rows matching an expression' },
    select: { label: 'Select', icon: 'select', color: '#3ddc97', description: 'Project or rename columns' },
    derive: { label: 'Derive', icon: 'derive', color: '#7c5cff', description: 'Compute a new column' },
    aggregate: { label: 'Aggregate', icon: 'aggregate', color: '#e879f9', description: 'Group and aggregate rows' },
    join: { label: 'Join', icon: 'join', color: '#58a6ff', description: 'Join another node on keys' },
    dedupe: { label: 'Dedupe', icon: 'dedupe', color: '#f4b740', description: 'Keep the first row per key' },
    sort: { label: 'Sort', icon: 'sort', color: '#a78bfa', description: 'Order rows by expressions' },
    limit: { label: 'Limit', icon: 'limit', color: '#94a3b8', description: 'Keep at most n rows' },
    sink: { label: 'Sink', icon: 'sink', color: '#3ddc97', description: 'Write to a lakehouse table' },
  };
  const KIND_ORDER = ['source', 'filter', 'select', 'derive', 'aggregate', 'join', 'dedupe', 'sort', 'limit', 'sink'];

  const NAV_TITLES = {
    home: 'Home', lakehouse: 'Lakehouse', pipelines: 'Pipelines', streams: 'Streams', reports: 'Reports', agent: 'Agent',
    plugins: 'Plugins', members: 'Members', jobs: 'Jobs', audit: 'Audit log',
  };

  function schemaColumns(source) {
    if (!source) return [];
    const raw = Array.isArray(source) ? source : (source.schema || source);
    const list = Array.isArray(raw) ? raw : (raw.columns || raw.fields || []);
    return list.map((c) => {
      if (typeof c === 'string') return { name: c, data_type: 'string', nullable: true };
      return {
        name: c.name || c.column || c.field || 'column',
        data_type: typeLabel(c.data_type || c.type || c.datatype || c.delta_type || 'string'),
        nullable: c.nullable !== false,
      };
    });
  }

  function normalizeTableInfo(t, fallbackDb) {
    if (!t) return null;
    const name = t.name || t.table || '';
    const database = t.database || t.db || fallbackDb || '';
    return {
      database,
      name,
      schema: schemaColumns(t),
      version: Number(t.version != null ? t.version : t.delta_version) || 0,
      row_count: Number(t.row_count != null ? t.row_count : t.rows) || 0,
      size_bytes: Number(t.size_bytes != null ? t.size_bytes : t.bytes) || 0,
      updated_at: t.updated_at || t.updatedAt || t.last_commit_at || 0,
      last_commit: t.last_commit || t.lastCommit || null,
    };
  }

  function tableIndex(state) {
    if (!state || !state.lake) return [];
    const lake = state.lake;
    const raw = lake.tables;
    let list = [];
    if (Array.isArray(raw)) list = raw;
    else if (raw && typeof raw === 'object') {
      for (const [db, tables] of Object.entries(raw)) {
        if (Array.isArray(tables)) {
          for (const t of tables) list.push(normalizeTableInfo(t, db));
        }
      }
    }
    return list.filter(Boolean).map((t) => normalizeTableInfo(t, t.database));
  }

  function normalizeQueryResult(result) {
    const raw = result || {};
    const columns = (raw.columns || []).map((c) => {
      if (typeof c === 'string') return { name: c, data_type: 'string', nullable: true };
      return {
        name: c.name || c.column || 'column',
        data_type: typeLabel(c.data_type || c.type || 'string'),
        nullable: c.nullable !== false,
      };
    });
    const rows = (raw.rows || []).map((row) => Array.isArray(row) ? row : columns.map((c) => row[c.name]));
    return {
      columns,
      rows,
      row_count: Number(raw.row_count != null ? raw.row_count : rows.length) || 0,
      truncated: !!raw.truncated,
      took_ms: Number(raw.took_ms != null ? raw.took_ms : raw.tookMs) || 0,
    };
  }

  function normalizeNode(n, i) {
    const kind = String(n.kind || n.type || 'source').toLowerCase();
    return {
      id: String(n.id || 'n' + (i + 1)),
      name: n.name || (KIND_META[kind] ? KIND_META[kind].label : 'Node'),
      kind: KIND_META[kind] ? kind : 'source',
      inputs: Array.isArray(n.inputs) ? n.inputs.map(String) : [],
      config: (n.config && typeof n.config === 'object') ? clone(n.config) : {},
      x: Number.isFinite(Number(n.x)) ? Number(n.x) : 40 + (i % 3) * 270,
      y: Number.isFinite(Number(n.y)) ? Number(n.y) : 40 + Math.floor(i / 3) * 150,
    };
  }

  function normalizePipeline(p) {
    const pipeline = p || {};
    const nodes = (pipeline.nodes || []).map(normalizeNode);
    return {
      id: String(pipeline.id || ''),
      name: pipeline.name || 'Untitled pipeline',
      description: pipeline.description || '',
      nodes,
      created_at: pipeline.created_at || pipeline.createdAt || 0,
      updated_at: pipeline.updated_at || pipeline.updatedAt || 0,
      last_run: pipeline.last_run || pipeline.lastRun || null,
    };
  }

  function normalizeRun(run) {
    if (!run) return null;
    return {
      pipeline_id: run.pipeline_id || run.pipelineId || '',
      status: run.status || 'ok',
      started_at: run.started_at || run.startedAt || 0,
      finished_at: run.finished_at || run.finishedAt || 0,
      nodes: (run.nodes || []).map((n) => ({
        node_id: n.node_id || n.nodeId || '',
        name: n.name || '',
        kind: n.kind || '',
        status: n.status || 'ok',
        rows_in: Number(n.rows_in != null ? n.rows_in : n.rowsIn) || 0,
        rows_out: Number(n.rows_out != null ? n.rows_out : n.rowsOut) || 0,
        ms: Number(n.ms) || 0,
        error: n.error || null,
        preview: Array.isArray(n.preview) ? n.preview : [],
      })),
      message: run.message || null,
    };
  }

  function normalizeStream(s) {
    if (!s) return null;
    const spec = s.spec || s;
    return {
      spec: {
        name: spec.name || '',
        database: spec.database || spec.db || '',
        table: spec.table || '',
        schema: schemaColumns(spec.schema || spec),
        flush_interval_ms: Number(spec.flush_interval_ms || spec.flushIntervalMs) || 750,
        max_batch: Number(spec.max_batch || spec.maxBatch) || 500,
        created_at: spec.created_at || spec.createdAt || 0,
      },
      pending: Number(s.pending) || 0,
      total_events: Number(s.total_events != null ? s.total_events : s.totalEvents) || 0,
      committed_events: Number(s.committed_events != null ? s.committed_events : s.committedEvents) || 0,
      last_flush_at: s.last_flush_at || s.lastFlushAt || null,
      last_error: s.last_error || s.lastError || null,
      target_version: Number(s.target_version != null ? s.target_version : s.targetVersion) || 0,
    };
  }

  function normalizeAgentConfig(cfg) {
    const raw = cfg || {};
    const presetsRaw = Array.isArray(raw.presets) && raw.presets.length ? raw.presets : DEFAULT_PRESETS;
    const presets = presetsRaw.map((p) => ({
      id: String(p.id),
      label: p.label || p.id,
      kind: p.kind || 'openai_compatible',
      base_url: p.base_url || p.baseUrl || '',
      default_model: p.default_model || p.defaultModel || '',
      env_var: p.env_var || p.envVar || '',
      needs_key: p.needs_key != null ? !!p.needs_key : true,
      notes: p.notes || '',
    }));
    const providers = (raw.providers || []).map((p) => {
      const normalized = {
        ...p,
        id: String(p.id),
        label: p.label || p.id,
        kind: p.kind || 'openai_compatible',
        base_url: p.base_url || p.baseUrl || '',
        model: p.model || p.default_model || '',
        api_key_env: p.api_key_env || p.apiKeyEnv || '',
        headers: p.headers || [],
        has_key: !!(p.has_key || p.hasKey || p.api_key_masked || p.apiKeyMasked || p.api_key),
        api_key_masked: p.api_key_masked || p.apiKeyMasked || (p.has_key || p.hasKey || p.api_key ? 'stored' : ''),
        needs_key: p.needs_key != null ? !!p.needs_key : p.needsKey,
        notes: p.notes || '',
      };
      delete normalized.api_key;
      delete normalized.apiKey;
      return normalized;
    });
    return {
      active_provider: raw.active_provider || raw.activeProvider || (providers[0] && providers[0].id) || null,
      providers,
      presets,
      max_steps: Number(raw.max_steps || raw.maxSteps) || 8,
      temperature: Number.isFinite(Number(raw.temperature)) ? Number(raw.temperature) : 0.2,
    };
  }

  function normalizeReport(r) {
    const raw = r || {};
    const pages = (raw.pages || []).map((p, i) => ({
      name: p.name || 'Page ' + (i + 1),
      active: p.active != null ? !!p.active : i === 0,
      visuals: (p.visuals || []).map((v, vi) => ({
        id: String(v.id || 'v' + (vi + 1)),
        title: v.title || 'Visual',
        kind: v.kind || 'visual',
      })),
    }));
    return { name: raw.name || 'Contoso Sales', pages };
  }

  function activeProvider(state) {
    if (!state || !state.agent) return null;
    const providers = state.agent.providers || [];
    const id = state.agent.active;
    return providers.find((p) => p.id === id) || providers[0] || null;
  }

  /* --- platform normalizers and role gates ------------------------------- */

  const ROLE_RANK = { viewer: 0, operator: 1, editor: 2, admin: 3 };
  const ROLE_LABEL = { viewer: 'Viewer', operator: 'Operator', editor: 'Editor', admin: 'Admin' };

  function normalizeWorkspace(w) {
    if (!w) return null;
    return {
      id: String(w.id || w.workspace || ''),
      name: w.name || w.id || 'Workspace',
      role: String(w.role || 'viewer').toLowerCase(),
    };
  }

  function normalizeProviderInfo(p) {
    if (!p) return null;
    const kind = String(p.kind || p.type || 'oidc').toLowerCase();
    return {
      id: String(p.id || p.provider || kind),
      label: p.label || p.name || p.id || kind,
      kind,
      issuer: p.issuer || p.issuer_url || p.issuerUrl || '',
    };
  }

  function normalizeMe(raw) {
    const source = raw || {};
    const user = source.user || source.identity || {};
    const workspaces = (source.workspaces || []).map(normalizeWorkspace).filter((w) => w && w.id);
    const active = normalizeWorkspace(source.active) || workspaces[0] || null;
    if (!active && user.email) {
      workspaces.push({ id: 'local', name: 'Local workspace', role: 'admin' });
    }
    const auth = source.auth || {};
    return {
      user: {
        subject: String(user.subject || user.sub || user.email || 'local'),
        email: String(user.email || user.subject || 'local@graphcraft'),
        name: user.name || user.display_name || user.displayName || user.email || 'Local operator',
        picture: user.picture || user.avatar || null,
      },
      workspaces,
      active: active || { id: 'local', name: 'Local workspace', role: 'admin' },
      auth: {
        mode: String(auth.mode || source.mode || 'local').toLowerCase(),
        providers: (auth.providers || source.providers || []).map(normalizeProviderInfo).filter(Boolean),
      },
    };
  }

  function hasSession() { return !!(app && app.me); }
  function activeWorkspace() { return app.me && app.me.active ? app.me.active : null; }
  function activeRole() {
    const ws = activeWorkspace();
    return ws && ROLE_RANK[ws.role] != null ? ws.role : 'viewer';
  }
  function roleAtLeast(role) { return (ROLE_RANK[activeRole()] || 0) >= (ROLE_RANK[role] || 0); }
  function isAdmin() { return !app.me || activeRole() === 'admin'; }
  function canWrite() { return !app.me || roleAtLeast('editor'); }
  function canRun() { return !app.me || roleAtLeast('operator'); }
  function canUseAgent() { return !app.me || activeRole() !== 'viewer'; }
  function roleLabel(role) { return ROLE_LABEL[role || activeRole()] || 'Viewer'; }

  function permissionToast(error, fallback) {
    if (error && error.status === 403) {
      toast('Your role (' + roleLabel() + ') cannot perform this action. Ask a workspace admin for editor or operator access.', 'error', 'Permission denied');
      return;
    }
    toast((error && error.message) || fallback || 'Request failed', 'error', 'Request failed');
  }

  function guardCapability(need, action) {
    const allowed = need === 'write' ? canWrite() : need === 'run' ? canRun() : need === 'agent' ? canUseAgent() : need === 'admin' ? isAdmin() : true;
    if (allowed) return true;
    const role = activeRole();
    const verb = need === 'write' ? 'change the workspace' : need === 'run' ? 'run or operate jobs' : need === 'agent' ? 'use the agent' : 'open the admin area';
    toast('Your role (' + roleLabel(role) + ') cannot ' + verb + '. ' + (need === 'admin' ? 'Ask an administrator.' : 'Ask for ' + (need === 'write' ? 'editor' : 'operator') + ' access.'), 'error', 'Permission denied');
    if (action) action.setAttribute('title', 'Requires ' + (need === 'admin' ? 'admin' : need === 'write' ? 'editor' : 'operator') + ' role (you are ' + roleLabel(role) + ')');
    return false;
  }

  function gateButton(button, need, label) {
    if (!button) return button;
    const allowed = need === 'write' ? canWrite() : need === 'run' ? canRun() : need === 'agent' ? canUseAgent() : need === 'admin' ? isAdmin() : true;
    if (!allowed) {
      button.disabled = true;
      button.setAttribute('aria-disabled', 'true');
      button.setAttribute('title', 'Requires ' + (need === 'admin' ? 'admin' : need === 'write' ? 'editor' : need === 'agent' ? 'operator' : 'operator') + ' role — you are ' + roleLabel());
      if (label) button.dataset.roleGate = label;
    }
    return button;
  }

  function statusChip(status) {
    const normalized = String(status || 'queued').toLowerCase();
    return el('span', { className: 'status-chip ' + normalized },
      el('span', { className: 'dot', 'aria-hidden': 'true' }), normalized);
  }

  function httpStatusChip(status) {
    const code = Number(status) || 0;
    const cls = code >= 500 ? 'http-5' : code >= 400 ? 'http-4' : code >= 300 ? 'http-3' : code >= 200 ? 'http-2' : 'queued';
    return el('span', { className: 'status-chip ' + cls, text: String(code || '—') });
  }

  function accessDenied(main, options) {
    const opts = options || {};
    const view = el('div', { className: 'view' },
      el('div', { className: 'panel access-denied' },
        el('div', { className: 'access-denied-icon' }, icon('lock')),
        el('h2', { text: opts.title || 'Administrator access required' }),
        el('p', { text: opts.message || 'This area is limited to workspace admins. You are signed in as ' + roleLabel() + '.' }),
        opts.actions || el('div', { className: 'empty-actions' },
          el('a', { className: 'btn btn-ghost', href: '#/home' }, icon('home'), 'Back to Home'))
      )
    );
    main.appendChild(view);
  }

  /* ======================================================================
     Section 3 — API client and mock fallback
     ====================================================================== */

  class ApiError extends Error {
    constructor(message, status) {
      super(message || 'Request failed');
      this.name = 'ApiError';
      this.status = status || 0;
    }
  }

  const API = {
    mode: 'server',
    mock: null,
    fallbackReason: '',

    async request(method, path, body, options) {
      const opts = options || {};
      if (API.mode === 'mock') return API.mock.handle(method, path, body);
      const init = { method, headers: {} };
      if (body !== undefined) {
        init.headers['Content-Type'] = 'application/json';
        init.body = JSON.stringify(body);
      }
      try {
        const response = await fetch(path, init);
        const contentType = response.headers.get('content-type') || '';
        let payload = null;
        if (contentType.includes('application/json')) {
          payload = await response.json().catch(() => null);
        } else {
          const text = await response.text();
          payload = text ? text : null;
        }
        if (!response.ok) {
          const message = (payload && payload.error) || (typeof payload === 'string' && payload) || (response.status + ' ' + response.statusText);
          throw new ApiError(message, response.status);
        }
        return payload;
      } catch (error) {
        if (error instanceof ApiError) throw error;
        if (opts.allowFallback === false) throw error;
        API.activateMock('Studio server unreachable — switched to mock data.');
        return API.mock.handle(method, path, body);
      }
    },

    async text(method, path) {
      if (API.mode === 'mock') return API.mock.handle(method, path);
      try {
        const response = await fetch(path, { method });
        const text = await response.text();
        if (!response.ok) {
          let message = response.status + ' ' + response.statusText;
          try { message = JSON.parse(text).error || message; } catch { /* plain text */ }
          throw new ApiError(message, response.status);
        }
        return text;
      } catch (error) {
        if (error instanceof ApiError) throw error;
        API.activateMock('Studio server unreachable — switched to mock data.');
        return API.mock.handle(method, path);
      }
    },

    activateMock(reason) {
      if (API.mode === 'mock' && API.mock) return;
      API.mode = 'mock';
      API.fallbackReason = reason || '';
      if (!API.mock) API.mock = new MockServer();
      if (API.fallbackReason) {
        setTimeout(() => {
          if (document.body && $('#toast-root')) toast(API.fallbackReason, 'info', 'Mock mode');
          API.fallbackReason = '';
        }, 0);
      }
      updateStatusMode(true);
    },
  };

  function api(method, path, body, options) { return API.request(method, path, body, options); }
  function apiText(method, path) { return API.text(method, path); }

  /* ======================================================================
     Section 4 — mock server: deterministic local workspace
     ====================================================================== */

  function rng(seed) {
    let state = seed >>> 0;
    return function () {
      state = (state + 0x6D2B79F5) >>> 0;
      let t = state;
      t = Math.imul(t ^ (t >>> 15), t | 1);
      t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  function columns(list) {
    return { columns: list.map(([name, type, nullable]) => ({ name, data_type: type, nullable: nullable !== false })) };
  }

  function isoDay(ms) { return new Date(ms).toISOString().slice(0, 10); }

  class MockServer {
    constructor(options) {
      const opts = options || {};
      this.root = '~/graphcraft-workspace';
      this.random = rng(0x9E3779B9);
      this.tables = new Map();
      this.pipelines = new Map();
      this.streams = new Map();
      this.jobs = new Map();
      this.sequence = 1000;
      this.signedIn = false;
      this.forceLogin = !!opts.forceLogin;
      this.roleOverride = String(opts.role || '').toLowerCase();
      this.agentConfig = {
        active_provider: 'openai',
        max_steps: 8,
        temperature: 0.2,
        providers: [
          {
            id: 'openai', label: 'OpenAI', kind: 'openai',
            base_url: 'https://api.openai.com/v1', model: 'gpt-4.1-mini',
            api_key_env: 'OPENAI_API_KEY', has_key: true, api_key_masked: 'sk-…4f2a',
            notes: 'Starter provider for the local demo',
          },
          {
            id: 'ollama', label: 'Ollama', kind: 'openai_compatible',
            base_url: 'http://127.0.0.1:11434/v1', model: 'llama3.2',
            needs_key: false, has_key: false, api_key_masked: '',
            notes: 'Local models, no key',
          },
        ],
      };
      this.reportPages = [
        {
          name: 'Sales overview',
          visuals: [
            { id: 'v1', title: 'Total sales', kind: 'kpi' },
            { id: 'v2', title: 'Margin %', kind: 'card' },
            { id: 'v3', title: 'Revenue by month', kind: 'line' },
            { id: 'v4', title: 'Revenue by continent', kind: 'column' },
            { id: 'v5', title: 'Top subcategories', kind: 'bar' },
            { id: 'v6', title: 'Mix by category', kind: 'donut' },
            { id: 'v7', title: 'Country detail', kind: 'table' },
          ],
        },
        {
          name: 'Deep dive',
          visuals: [
            { id: 'v8', title: 'Continent', kind: 'slicer' },
            { id: 'v9', title: 'Headline', kind: 'multi-row card' },
            { id: 'v10', title: '2024 YTD vs last year', kind: 'gauge' },
            { id: 'v11', title: 'Units by line', kind: 'funnel' },
            { id: 'v12', title: 'Revenue and margin % by month', kind: 'combo' },
            { id: 'v13', title: 'Margin contribution by brand', kind: 'waterfall' },
            { id: 'v14', title: 'Revenue by continent and year', kind: 'matrix' },
            { id: 'v15', title: 'Revenue by product', kind: 'treemap' },
          ],
        },
      ];
      this.seedLake();
      this.seedPipelines();
      this.seedStreams();
      this.seedPlatform();
      this.autoTimer = setInterval(() => {
        const stream = this.streams.get('live_orders');
        if (!stream) return;
        this.acceptEvents(stream, [this.makeEvent()]);
      }, 5000);
    }

    /* --- seeding ------------------------------------------------------- */

    seedLake() {
      const products = [
        ['Aurora', 'Hardware', 'Sensor Kit', 420],
        ['Aurora', 'Hardware', 'Gateway', 780],
        ['Aurora', 'Hardware', 'Edge Hub', 1240],
        ['Meridian', 'Software', 'Analytics Seat', 210],
        ['Meridian', 'Software', 'Automation Pack', 640],
        ['Meridian', 'Software', 'Data Connector', 180],
        ['Kestrel', 'Services', 'Onboarding', 2600],
        ['Kestrel', 'Services', 'Support Plan', 1450],
        ['Kestrel', 'Services', 'Workshop', 3200],
        ['Nimbus', 'Hardware', 'Drone Unit', 5200],
        ['Nimbus', 'Hardware', 'Battery Pack', 360],
        ['Nimbus', 'Software', 'Fleet Console', 930],
      ];
      const territories = [
        ['Europe', 'Germany', 'EMEA'],
        ['Europe', 'France', 'EMEA'],
        ['Europe', 'United Kingdom', 'EMEA'],
        ['North America', 'United States', 'AMER'],
        ['North America', 'Canada', 'AMER'],
        ['Asia Pacific', 'Japan', 'APAC'],
        ['Asia Pacific', 'Australia', 'APAC'],
        ['Latin America', 'Brazil', 'LATAM'],
      ];
      const productRows = products.map((p, i) => [i + 1, p[0], p[1], p[2], p[3]]);
      const territoryRows = territories.map((t, i) => [i + 1, t[0], t[1], t[2]]);
      const productSchema = columns([
        ['product_key', 'long', false], ['category', 'string'], ['subcategory', 'string'], ['product', 'string'], ['price', 'double'],
      ]);
      const territorySchema = columns([
        ['territory_key', 'long', false], ['continent', 'string'], ['country', 'string'], ['region', 'string'],
      ]);

      const calendarRows = [];
      const start = Date.UTC(2023, 0, 1);
      const end = Date.UTC(2024, 11, 31);
      const monthNames = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
      for (let ms = start; ms <= end; ms += 86400000) {
        const d = new Date(ms);
        const month = d.getUTCMonth() + 1;
        const quarter = Math.floor((month - 1) / 3) + 1;
        calendarRows.push([isoDay(ms), d.getUTCFullYear(), 'Q' + quarter, monthNames[month - 1], month]);
      }
      const calendarSchema = columns([
        ['date', 'date'], ['year', 'long'], ['quarter', 'string'], ['month', 'string'], ['month_index', 'long'],
      ]);

      const salesRows = [];
      let orderNo = 1;
      for (const year of [2023, 2024]) {
        for (let month = 1; month <= 12; month++) {
          const season = 1 + 0.18 * Math.sin(((month - 4) / 6));
          const growth = year === 2024 ? 1.16 : 1;
          for (let ti = 0; ti < territories.length; ti++) {
            for (let pi = 0; pi < products.length; pi++) {
              const lines = this.random() > 0.42 ? 2 : 1;
              for (let line = 0; line < lines; line++) {
                const qty = 1 + Math.floor(this.random() * 18);
                const discount = 0.86 + this.random() * 0.16;
                const revenue = products[pi][3] * qty * discount * season * growth;
                const cost = revenue * (0.52 + this.random() * 0.16);
                const day = 1 + Math.floor(this.random() * 27);
                const date = isoDay(Date.UTC(year, month - 1, day));
                salesRows.push([
                  'SO-' + String(orderNo).padStart(6, '0'),
                  date,
                  pi + 1,
                  ti + 1,
                  qty,
                  Math.round(revenue * 100) / 100,
                  Math.round(cost * 100) / 100,
                ]);
                orderNo++;
              }
            }
          }
        }
      }
      const salesSchema = columns([
        ['order_id', 'string', false], ['order_date', 'date'], ['product_key', 'long'], ['territory_key', 'long'],
        ['order_quantity', 'long'], ['total_sales', 'double'], ['total_cost', 'double'],
      ]);

      const campaignRows = [];
      const channels = ['Search', 'Social', 'Events', 'Email', 'Partner'];
      for (let i = 0; i < 36; i++) {
        const startMs = Date.UTC(2024, i % 12, 1 + (i % 27));
        const budget = 4000 + Math.round(this.random() * 22000);
        const spend = Math.round(budget * (0.62 + this.random() * 0.35));
        const conversions = 40 + Math.round(this.random() * 860);
        campaignRows.push([
          'CMP-' + String(1001 + i),
          channels[i % channels.length],
          isoDay(startMs),
          budget,
          spend,
          conversions,
          Math.round(conversions * (48 + this.random() * 80) * 100) / 100,
        ]);
      }
      const campaignSchema = columns([
        ['campaign_id', 'string', false], ['channel', 'string'], ['start_date', 'date'], ['budget', 'double'],
        ['spend', 'double'], ['conversions', 'long'], ['revenue', 'double'],
      ]);

      const dailyRevenueRows = [
        ['Europe', 2841332.5, 844, 43.1],
        ['North America', 3189244.2, 956, 42.6],
        ['Asia Pacific', 1418733.9, 431, 41.8],
        ['Latin America', 693811.4, 203, 39.7],
      ];
      const dailyRevenueSchema = columns([
        ['continent', 'string'], ['revenue', 'double'], ['orders', 'long'], ['margin_pct', 'double'],
      ]);

      const liveRows = [];
      for (let i = 0; i < 1180; i++) {
        const region = territories[i % territories.length][1];
        const product = products[i % products.length][2];
        const qty = 1 + (i % 7);
        const price = products[i % products.length][3];
        const total = Math.round(price * qty * (0.9 + (i % 5) * 0.02) * 100) / 100;
        const at = Date.now() - (1180 - i) * 46000;
        liveRows.push([
          'LIVE-' + String(900000 + i), region, product, qty, total,
          new Date(at).toISOString(), new Date(at).toISOString(), 'live_orders',
        ]);
      }
      const liveSchema = columns([
        ['order_id', 'string'], ['region', 'string'], ['product', 'string'], ['quantity', 'long'], ['total', 'double'],
        ['event_time', 'timestamp'], ['_ingest_ts', 'timestamp'], ['_stream', 'string'],
      ]);

      this.addSeedTable('sales', 'sales', salesSchema, salesRows, 14, Date.now() - 1000 * 60 * 18);
      this.addSeedTable('sales', 'product', productSchema, productRows, 3, Date.now() - 1000 * 60 * 60 * 26);
      this.addSeedTable('sales', 'territory', territorySchema, territoryRows, 2, Date.now() - 1000 * 60 * 60 * 51);
      this.addSeedTable('sales', 'calendar', calendarSchema, calendarRows, 6, Date.now() - 1000 * 60 * 60 * 12);
      this.addSeedTable('sales', 'daily_revenue', dailyRevenueSchema, dailyRevenueRows, 9, Date.now() - 1000 * 60 * 7);
      this.addSeedTable('sales', 'live_orders', liveSchema, liveRows, 23, Date.now() - 1000 * 60 * 2);
      this.addSeedTable('marketing', 'campaigns', campaignSchema, campaignRows, 5, Date.now() - 1000 * 60 * 60 * 5);
    }

    addSeedTable(database, name, schema, rows, version, updatedAt) {
      const key = (database + '.' + name).toLowerCase();
      const size = rows.length * 128 + 2048;
      this.tables.set(key, {
        database, name, schema, rows, version,
        updated_at: updatedAt,
        last_commit: String(version).padStart(20, '0') + '.json',
        size_bytes: size,
      });
    }

    seedPipelines() {
      const p = {
        id: 'daily_revenue',
        name: 'Daily revenue by region',
        description: 'Sales joined to territory, aggregated and written to daily_revenue.',
        nodes: [
          { id: 'n1', name: 'Sales lines', kind: 'source', inputs: [], config: { database: 'sales', table: 'sales', limit: 100000 }, x: 34, y: 34 },
          { id: 'n2', name: 'Territory', kind: 'source', inputs: [], config: { database: 'sales', table: 'territory', limit: 1000 }, x: 34, y: 200 },
          { id: 'n3', name: 'Join territory', kind: 'join', inputs: ['n1', 'n2'], config: { with: 'n2', on: [{ left: 'territory_key', right: 'territory_key' }], how: 'inner' }, x: 296, y: 112 },
          { id: 'n4', name: 'Revenue by continent', kind: 'aggregate', inputs: ['n3'], config: { group_by: ['continent'], aggregations: [{ name: 'revenue', func: 'sum', expr: 'total_sales' }, { name: 'orders', func: 'count', expr: 'order_id' }] }, x: 558, y: 112 },
          { id: 'n5', name: 'Sort revenue', kind: 'sort', inputs: ['n4'], config: { by: [{ expr: 'revenue', desc: true }] }, x: 820, y: 50 },
          { id: 'n6', name: 'Write daily_revenue', kind: 'sink', inputs: ['n5'], config: { database: 'sales', table: 'daily_revenue', mode: 'overwrite' }, x: 820, y: 190 },
        ],
        created_at: Date.now() - 86400000 * 4,
        updated_at: Date.now() - 1000 * 60 * 9,
      };
      p.last_run = this.runPipeline(p, false);
      this.pipelines.set(p.id, p);

      const live = {
        id: 'live_order_quality',
        name: 'Live order quality',
        description: 'Filter suspicious live orders and land clean rows in a staging table.',
        nodes: [
          { id: 'n1', name: 'live_orders', kind: 'source', inputs: [], config: { database: 'sales', table: 'live_orders', limit: 50000 }, x: 60, y: 70 },
          { id: 'n2', name: 'Plausible totals', kind: 'filter', inputs: ['n1'], config: { expr: "total > 100 and region != 'Unknown'" }, x: 330, y: 70 },
          { id: 'n3', name: 'Order day', kind: 'derive', inputs: ['n2'], config: { name: 'order_day', expr: "date_trunc('day', event_time)" }, x: 600, y: 70 },
          { id: 'n4', name: 'Write staged_orders', kind: 'sink', inputs: ['n3'], config: { database: 'sales', table: 'staged_orders', mode: 'append' }, x: 870, y: 70 },
        ],
        created_at: Date.now() - 86400000 * 2,
        updated_at: Date.now() - 1000 * 60 * 60 * 7,
      };
      live.last_run = this.runPipeline(live, false);
      this.pipelines.set(live.id, live);

      const commission = {
        id: 'commission_rollup',
        name: 'Commission rollup',
        description: 'Draft pipeline for monthly commission review. Not run yet.',
        nodes: [
          { id: 'n1', name: 'Campaigns', kind: 'source', inputs: [], config: { database: 'marketing', table: 'campaigns', limit: 10000 }, x: 60, y: 90 },
          { id: 'n2', name: 'By channel', kind: 'aggregate', inputs: ['n1'], config: { group_by: ['channel'], aggregations: [{ name: 'spend', func: 'sum', expr: 'spend' }, { name: 'conversions', func: 'sum', expr: 'conversions' }] }, x: 340, y: 90 },
        ],
        created_at: Date.now() - 86400000,
        updated_at: Date.now() - 1000 * 60 * 60 * 4,
        last_run: null,
      };
      this.pipelines.set(commission.id, commission);
    }

    seedStreams() {
      const spec = {
        name: 'live_orders',
        database: 'sales',
        table: 'live_orders',
        schema: columns([
          ['order_id', 'string', false], ['region', 'string'], ['product', 'string'],
          ['quantity', 'long'], ['total', 'double'], ['event_time', 'timestamp'],
        ]),
        flush_interval_ms: 750,
        max_batch: 500,
        created_at: Date.now() - 86400000 * 6,
      };
      const events = [];
      let seq = 1152;
      for (let i = 0; i < 28; i++) {
        const event = this.makeEvent(900000 + i);
        events.push({ seq: seq++, at: Date.now() - (28 - i) * 1400, event });
        this.pendingEvents = this.pendingEvents || [];
      }
      const stream = {
        spec,
        events,
        pending: 0,
        pendingEvents: [],
        committed: 1180,
        total: 1180,
        last_flush_at: Date.now() - 1000 * 60 * 2,
        last_error: null,
        next_seq: seq,
      };
      this.streams.set(spec.name, stream);
    }

    seedPlatform() {
      const now = Date.now();
      this.workspaces = [
        { id: 'contoso', name: 'Contoso Sales', role: 'admin' },
        { id: 'northwind', name: 'Northwind Ops', role: 'editor' },
      ];
      if (this.roleOverride && ROLE_RANK[this.roleOverride] != null) {
        this.workspaces[0].role = this.roleOverride;
        this.workspaces[1].role = this.roleOverride;
      }
      this.activeWorkspaceId = 'contoso';
      this.platformSequence = 1100;
      this.authProviders = [
        { id: 'okta', label: 'Okta', kind: 'okta', issuer: 'https://contoso.okta.com/oauth2/default' },
        { id: 'google', label: 'Google Workspace', kind: 'google', issuer: 'https://accounts.google.com' },
      ];
      this.members = [
        { subject: 'you@contoso.example', email: 'you@contoso.example', name: 'You', workspace: 'contoso', role: 'admin', source: 'bootstrap' },
        { subject: 'you@contoso.example', email: 'you@contoso.example', name: 'You', workspace: 'northwind', role: 'editor', source: 'bootstrap' },
        { subject: 'ada@contoso.example', email: 'ada@contoso.example', name: 'Ada Lovelace', workspace: 'contoso', role: 'editor', source: 'group:graphcraft-editors' },
        { subject: 'grace@contoso.example', email: 'grace@contoso.example', name: 'Grace Hopper', workspace: 'contoso', role: 'operator', source: 'manual' },
        { subject: 'linus@contoso.example', email: 'linus@contoso.example', name: 'Linus Torvalds', workspace: 'contoso', role: 'viewer', source: 'manual' },
        { subject: 'sam@northwind.example', email: 'sam@northwind.example', name: 'Sam Carter', workspace: 'northwind', role: 'admin', source: 'bootstrap' },
        { subject: 'ripley@northwind.example', email: 'ripley@northwind.example', name: 'Ellen Ripley', workspace: 'northwind', role: 'operator', source: 'group:graphcraft-operators' },
      ];
      this.plugins = [
        {
          manifest: {
            id: 'sap-odata', name: 'SAP OData Connector', version: '1.2.0',
            description: 'Reads purchase orders and vendor master data from an SAP OData service into the lakehouse.',
            kind: 'connector',
            capabilities: ['network', 'secrets:SAP_TOKEN', 'lake.write'],
            entrypoint: { command: 'python', args: ['plugin.py'], cwd: null },
            config_schema: { type: 'object', properties: { base_url: { type: 'string' }, entity: { type: 'string' } } },
            secret_env: { SAP_TOKEN: 'SAP_TOKEN' },
            tools: [
              { name: 'fetch_entity', description: 'Fetch an OData entity set into a Delta table' },
              { name: 'ping', description: 'Check credentials and endpoint reachability' },
            ],
          },
          enabled: true,
          installed_at: now - 86400000 * 3,
          path: '~/graphcraft-workspace/plugins/sap-odata',
          last_error: null,
        },
        {
          manifest: {
            id: 'snowflake-reader', name: 'Snowflake Reader', version: '0.9.4',
            description: 'Runs a read-only SQL statement against Snowflake and lands the result as a staging table.',
            kind: 'connector',
            capabilities: ['network', 'secrets:SNOWFLAKE_PASSWORD', 'lake.write'],
            entrypoint: { command: 'python', args: ['plugin.py'], cwd: null },
            config_schema: { type: 'object', properties: { account: { type: 'string' }, query: { type: 'string' } } },
            secret_env: { SNOWFLAKE_PASSWORD: 'SNOWFLAKE_PASSWORD' },
            tools: [{ name: 'query', description: 'Run a SELECT and write rows to a table' }],
          },
          enabled: true,
          installed_at: now - 86400000 * 8,
          path: '~/graphcraft-workspace/plugins/snowflake-reader',
          last_error: null,
        },
        {
          manifest: {
            id: 'exec-briefing', name: 'Executive Briefing', version: '1.0.1',
            description: 'Adds a compact executive briefing page to the report model with the KPIs that matter this week.',
            kind: 'visual',
            capabilities: ['lake.read'],
            entrypoint: { command: 'python', args: ['plugin.py'], cwd: null },
            config_schema: { type: 'object', properties: { page_title: { type: 'string' } } },
            secret_env: {},
            tools: [{ name: 'build_page', description: 'Return visual metadata for a briefing page' }],
          },
          enabled: false,
          installed_at: now - 86400000 * 12,
          path: '~/graphcraft-workspace/plugins/exec-briefing',
          last_error: 'Disabled after the last workspace backup.',
        },
      ];
      this.platformJobs = [
        {
          id: 'job_1048', workspace: 'contoso', kind: 'pipeline_run', payload: { pipeline_id: 'live_order_quality' },
          status: 'running', created_at: now - 1000 * 62, started_at: now - 1000 * 58, finished_at: null,
          attempts: 1, max_attempts: 3, actor: 'you@contoso.example', result: null, error: null,
        },
        {
          id: 'job_1047', workspace: 'contoso', kind: 'pipeline_run', payload: { pipeline_id: 'daily_revenue' },
          status: 'queued', created_at: now - 1000 * 44, started_at: null, finished_at: null,
          attempts: 0, max_attempts: 3, actor: 'ada@contoso.example', result: null, error: null,
        },
        {
          id: 'job_1046', workspace: 'contoso', kind: 'pipeline_run', payload: { pipeline_id: 'daily_revenue' },
          status: 'ok', created_at: now - 1000 * 60 * 42, started_at: now - 1000 * 60 * 41, finished_at: now - 1000 * 60 * 40,
          attempts: 1, max_attempts: 3, actor: 'you@contoso.example',
          result: { pipeline_id: 'daily_revenue', status: 'ok', nodes: 6, rows_out: 4 }, error: null,
        },
        {
          id: 'job_1045', workspace: 'contoso', kind: 'pipeline_run', payload: { pipeline_id: 'commission_rollup' },
          status: 'error', created_at: now - 1000 * 60 * 88, started_at: now - 1000 * 60 * 87, finished_at: now - 1000 * 60 * 86,
          attempts: 3, max_attempts: 3, actor: 'grace@contoso.example',
          result: null, error: 'Sink marketing.channel_spend was not found after 3 attempts.',
        },
        {
          id: 'job_1044', workspace: 'contoso', kind: 'pipeline_run', payload: { pipeline_id: 'daily_revenue' },
          status: 'cancelled', created_at: now - 1000 * 60 * 60 * 3, started_at: now - 1000 * 60 * 60 * 3, finished_at: now - 1000 * 60 * 60 * 3 + 4000,
          attempts: 1, max_attempts: 3, actor: 'you@contoso.example', result: null, error: 'Cancelled by operator',
        },
        {
          id: 'job_1039', workspace: 'northwind', kind: 'pipeline_run', payload: { pipeline_id: 'daily_revenue' },
          status: 'ok', created_at: now - 1000 * 60 * 60 * 5, started_at: now - 1000 * 60 * 60 * 5, finished_at: now - 1000 * 60 * 60 * 5 + 900,
          attempts: 1, max_attempts: 3, actor: 'sam@northwind.example',
          result: { pipeline_id: 'daily_revenue', status: 'ok', nodes: 6, rows_out: 4 }, error: null,
        },
      ];
      this.audit = [
        { at: now - 1000 * 58, actor: 'you@contoso.example', email: 'you@contoso.example', workspace: 'contoso', method: 'POST', path: '/api/jobs', status: 202, action: 'job.enqueue' },
        { at: now - 1000 * 62, actor: 'you@contoso.example', email: 'you@contoso.example', workspace: 'contoso', method: 'POST', path: '/api/jobs', status: 202, action: 'job.enqueue' },
        { at: now - 1000 * 240, actor: 'ada@contoso.example', email: 'ada@contoso.example', workspace: 'contoso', method: 'PUT', path: '/api/pipelines/daily_revenue', status: 200, action: 'pipeline.update' },
        { at: now - 1000 * 360, actor: 'you@contoso.example', email: 'you@contoso.example', workspace: 'contoso', method: 'POST', path: '/api/platform/plugins/exec-briefing/enable', status: 200, action: 'plugin.disable' },
        { at: now - 1000 * 420, actor: 'you@contoso.example', email: 'you@contoso.example', workspace: 'contoso', method: 'POST', path: '/api/platform/members', status: 200, action: 'member.upsert' },
        { at: now - 1000 * 520, actor: 'you@contoso.example', email: 'you@contoso.example', workspace: 'contoso', method: 'POST', path: '/api/lake/tables', status: 201, action: 'table.create' },
        { at: now - 1000 * 610, actor: 'grace@contoso.example', email: 'grace@contoso.example', workspace: 'contoso', method: 'POST', path: '/api/streams/live_orders/flush', status: 200, action: 'stream.flush' },
        { at: now - 1000 * 700, actor: 'unknown', email: '', workspace: 'contoso', method: 'GET', path: '/auth/callback', status: 302, action: 'auth.login' },
        { at: now - 1000 * 820, actor: 'you@contoso.example', email: 'you@contoso.example', workspace: 'contoso', method: 'POST', path: '/api/platform/select-workspace', status: 200, action: 'workspace.select' },
        { at: now - 1000 * 960, actor: 'you@contoso.example', email: 'you@contoso.example', workspace: 'contoso', method: 'POST', path: '/api/platform/plugins/install', status: 201, action: 'plugin.install' },
        { at: now - 1000 * 60 * 60 * 4, actor: 'sam@northwind.example', email: 'sam@northwind.example', workspace: 'northwind', method: 'POST', path: '/api/pipelines/daily_revenue/run', status: 200, action: 'pipeline.run' },
        { at: now - 1000 * 60 * 60 * 6, actor: 'ripley@northwind.example', email: 'ripley@northwind.example', workspace: 'northwind', method: 'POST', path: '/api/platform/select-workspace', status: 200, action: 'workspace.select' },
      ];
      this.lineageTables = [
        { database: 'sales', name: 'sales' },
        { database: 'sales', name: 'territory' },
        { database: 'sales', name: 'daily_revenue' },
        { database: 'sales', name: 'live_orders' },
        { database: 'sales', name: 'staged_orders' },
        { database: 'marketing', name: 'campaigns' },
        { database: 'marketing', name: 'channel_spend' },
      ];
      this.lineageEdges = [
        { from: 'sales.sales', to: 'sales.daily_revenue', pipeline: 'Daily revenue by region' },
        { from: 'sales.territory', to: 'sales.daily_revenue', pipeline: 'Daily revenue by region' },
        { from: 'sales.live_orders', to: 'sales.staged_orders', pipeline: 'Live order quality' },
        { from: 'marketing.campaigns', to: 'marketing.channel_spend', pipeline: 'Commission rollup' },
      ];
    }

    workspaceRoot() {
      return this.activeWorkspaceId === 'contoso' || !this.activeWorkspaceId
        ? this.root
        : this.root + '/' + this.activeWorkspaceId;
    }

    activeWorkspace() {
      return this.workspaces.find((w) => w.id === this.activeWorkspaceId) || this.workspaces[0];
    }

    authMe() {
      const active = this.activeWorkspace();
      return {
        user: { subject: 'you@contoso.example', email: 'you@contoso.example', name: 'Local operator', picture: null },
        workspaces: clone(this.workspaces),
        active: clone(active),
        auth: { mode: 'local', providers: clone(this.authProviders) },
      };
    }

    recordAudit(action, method, path, status) {
      const active = this.activeWorkspace();
      this.audit.unshift({
        at: Date.now(), actor: 'you@contoso.example', email: 'you@contoso.example',
        workspace: active ? active.id : 'contoso', method, path, status, action,
      });
      if (this.audit.length > 300) this.audit.length = 300;
    }

    findPlugin(id) {
      return this.plugins.find((p) => p.manifest && p.manifest.id === id) || null;
    }


    makeEvent(orderNo) {
      const territories = ['Germany', 'France', 'United Kingdom', 'United States', 'Canada', 'Japan', 'Australia', 'Brazil'];
      const products = ['Sensor Kit', 'Gateway', 'Analytics Seat', 'Automation Pack', 'Support Plan', 'Drone Unit', 'Fleet Console'];
      const qty = 1 + Math.floor(this.random() * 6);
      const price = [420, 780, 210, 640, 1450, 5200, 930][Math.floor(this.random() * 7)];
      const n = orderNo || (900500 + Math.floor(this.random() * 4000));
      return {
        order_id: 'LIVE-' + n,
        region: territories[Math.floor(this.random() * territories.length)],
        product: products[Math.floor(this.random() * products.length)],
        quantity: qty,
        total: Math.round(price * qty * 100) / 100,
        event_time: new Date().toISOString(),
      };
    }

    acceptEvents(stream, events) {
      const accepted = [];
      for (const event of events) {
        const seq = stream.next_seq++;
        const row = { seq, at: Date.now(), event };
        stream.events.push(row);
        stream.pendingEvents.push(row);
        stream.pending++;
        stream.total++;
        accepted.push(row);
      }
      if (stream.events.length > 240) stream.events = stream.events.slice(-240);
      return {
        accepted: accepted.length,
        pending: stream.pending,
        seq_from: accepted.length ? accepted[0].seq : stream.next_seq,
        seq_to: accepted.length ? accepted[accepted.length - 1].seq : stream.next_seq - 1,
      };
    }

    /* --- helpers ------------------------------------------------------- */

    tableKey(db, name) { return (String(db) + '.' + String(name)).toLowerCase(); }

    getTable(db, name) {
      return this.tables.get(this.tableKey(db, name)) || null;
    }

    findTable(ref) {
      const parts = String(ref).replace(/[`"]/g, '').split('.');
      if (parts.length >= 2) return this.getTable(parts[0], parts[1]);
      const needle = parts[0].toLowerCase();
      for (const table of this.tables.values()) if (table.name.toLowerCase() === needle) return table;
      return null;
    }

    info(table) {
      return {
        database: table.database,
        name: table.name,
        schema: clone(table.schema),
        version: table.version,
        row_count: table.rows.length,
        size_bytes: table.size_bytes + Math.round(table.rows.length * (table.version || 1) * 2),
        updated_at: table.updated_at,
        last_commit: String(table.version).padStart(20, '0') + '.json',
      };
    }

    databases() {
      const names = [];
      for (const t of this.tables.values()) if (!names.includes(t.database)) names.push(t.database);
      return names.sort();
    }

    tablesIn(db) {
      return Array.from(this.tables.values())
        .filter((t) => !db || t.database.toLowerCase() === String(db).toLowerCase())
        .map((t) => this.info(t));
    }

    state() {
      return {
        root: this.workspaceRoot(),
        workspace: this.activeWorkspace() ? clone(this.activeWorkspace()) : null,
        lake: {
          databases: this.databases(),
          tables: Array.from(this.tables.values()).map((t) => this.info(t)),
        },
        streams: this.streamStatuses(),
        pipelines: this.pipelineSummaries(),
        report: {
          name: 'Contoso Sales',
          pages: this.reportPages.length,
          visuals: this.reportPages.reduce((sum, p) => sum + p.visuals.length, 0),
        },
        agent: {
          active: this.agentConfig.active_provider,
          providers: this.maskedProviders(),
        },
      };
    }

    streamStatuses() { return Array.from(this.streams.values()).map((s) => this.streamStatus(s)); }

    streamStatus(stream) {
      const table = this.getTable(stream.spec.database, stream.spec.table);
      return {
        spec: clone(stream.spec),
        pending: stream.pending,
        total_events: stream.total,
        committed_events: stream.committed,
        last_flush_at: stream.last_flush_at,
        last_error: stream.last_error,
        target_version: table ? table.version : 0,
      };
    }

    pipelineSummaries() {
      return Array.from(this.pipelines.values()).map((p) => ({
        id: p.id,
        name: p.name,
        description: p.description,
        node_count: p.nodes.length,
        updated_at: p.updated_at,
        last_run: p.last_run ? p.last_run.status : null,
      })).sort((a, b) => toMs(b.updated_at) - toMs(a.updated_at));
    }

    maskedProviders() {
      return this.agentConfig.providers.map((p) => ({
        id: p.id,
        label: p.label,
        kind: p.kind,
        base_url: p.base_url,
        model: p.model,
        api_key_env: p.api_key_env || '',
        has_key: !!p.has_key,
        api_key_masked: p.has_key ? (p.api_key_masked || 'stored') : '',
        needs_key: !!p.needs_key,
        notes: p.notes || '',
      }));
    }

    maskedConfig() {
      return {
        active_provider: this.agentConfig.active_provider,
        providers: this.maskedProviders(),
        presets: DEFAULT_PRESETS,
        max_steps: this.agentConfig.max_steps,
        temperature: this.agentConfig.temperature,
      };
    }

    createPipeline(name, description, nodes) {
      let id = slugify(name);
      let suffix = 2;
      while (this.pipelines.has(id)) id = slugify(name) + '_' + suffix++;
      const pipeline = {
        id,
        name: name || 'Untitled pipeline',
        description: description || '',
        nodes: nodes || [],
        created_at: Date.now(),
        updated_at: Date.now(),
        last_run: null,
      };
      this.pipelines.set(id, pipeline);
      return clone(pipeline);
    }

    planPipeline(prompt) {
      const text = String(prompt || '').toLowerCase();
      const base = 'Agent plan';
      const name = prompt ? truncate(prompt.replace(/\s+/g, ' ').trim(), 42) : 'Agent plan';
      const nodes = [];
      let x = 60;
      const push = (node) => {
        node.x = x;
        node.y = 84;
        x += 270;
        nodes.push(node);
      };
      const useRegion = /region|continent|territor/.test(text);
      const useDaily = /daily|day|date/.test(text);
      push({ id: 'n1', name: 'Sales lines', kind: 'source', inputs: [], config: { database: 'sales', table: 'sales', limit: 100000 } });
      if (useRegion) {
        nodes.push({ id: 'n2', name: 'Territory', kind: 'source', inputs: [], config: { database: 'sales', table: 'territory', limit: 1000 }, x: 60, y: 224 });
        push({ id: 'n3', name: 'Join territory', kind: 'join', inputs: ['n1', 'n2'], config: { with: 'n2', on: [{ left: 'territory_key', right: 'territory_key' }], how: 'inner' } });
        push({ id: 'n4', name: 'Revenue by continent', kind: 'aggregate', inputs: ['n3'], config: { group_by: ['continent'], aggregations: [{ name: 'revenue', func: 'sum', expr: 'total_sales' }] } });
      } else if (useDaily) {
        push({ id: 'n2', name: 'Order day', kind: 'derive', inputs: ['n1'], config: { name: 'day', expr: "date_trunc('day', order_date)" } });
        push({ id: 'n3', name: 'Daily revenue', kind: 'aggregate', inputs: ['n2'], config: { group_by: ['day'], aggregations: [{ name: 'revenue', func: 'sum', expr: 'total_sales' }] } });
      } else {
        push({ id: 'n2', name: 'Large orders', kind: 'filter', inputs: ['n1'], config: { expr: 'total_sales > 250' } });
        push({ id: 'n3', name: 'Choose columns', kind: 'select', inputs: ['n2'], config: { columns: [{ name: 'order_id', expr: 'order_id' }, { name: 'total', expr: 'total_sales' }] } });
      }
      const last = nodes[nodes.length - 1];
      push({ id: 'n' + (nodes.length + 1), name: 'Sort output', kind: 'sort', inputs: [last.id], config: { by: [{ expr: useRegion ? 'revenue' : (useDaily ? 'revenue' : 'total'), desc: true }] } });
      const sorted = nodes[nodes.length - 1];
      push({ id: 'n' + (nodes.length + 1), name: 'Write gold table', kind: 'sink', inputs: [sorted.id], config: { database: 'sales', table: 'agent_gold', mode: 'overwrite' } });
      const created = this.createPipeline('Plan · ' + name, 'Generated from: ' + (prompt || base), nodes);
      return clone(created);
    }

    runPipeline(pipeline, write) {
      const nodeMap = new Map(pipeline.nodes.map((n) => [n.id, n]));
      const order = [];
      const visiting = new Set();
      const visited = new Set();
      const visit = (node) => {
        if (visited.has(node.id)) return;
        if (visiting.has(node.id)) return;
        visiting.add(node.id);
        for (const input of node.inputs) {
          const source = nodeMap.get(input);
          if (source) visit(source);
        }
        visiting.delete(node.id);
        visited.add(node.id);
        order.push(node);
      };
      pipeline.nodes.forEach(visit);

      const results = new Map();
      const runs = [];
      const started = Date.now() - 800;
      let failed = false;
      for (const node of order) {
        const inputs = node.inputs.map((id) => results.get(id)).filter(Boolean);
        const skipped = failed || inputs.some((r) => r.status !== 'ok');
        const rowsIn = inputs.reduce((sum, r) => sum + r.rows_out, 0);
        let rowsOut = 0;
        let status = skipped ? 'skipped' : 'ok';
        let error = null;
        const config = node.config || {};
        if (!skipped) {
          if (node.kind === 'source') {
            const table = this.getTable(config.database, config.table);
            if (!table) { status = 'error'; error = 'Unknown table ' + config.database + '.' + config.table; }
            else rowsOut = Math.min(table.rows.length, Number(config.limit) || table.rows.length);
          } else if (node.kind === 'filter') {
            rowsOut = Math.max(0, Math.round(rowsIn * 0.42));
          } else if (node.kind === 'select' || node.kind === 'derive') {
            rowsOut = rowsIn;
          } else if (node.kind === 'aggregate') {
            const groups = config.group_by || [];
            if (!groups.length) rowsOut = 1;
            else {
              const g = String(groups[0]).toLowerCase();
              rowsOut = g.includes('continent') ? 4 : g.includes('country') ? 8 : g.includes('day') ? 31
                : g.includes('month') ? 12 : g.includes('product') ? 12 : g.includes('channel') ? 5 : Math.min(rowsIn, 6);
            }
          } else if (node.kind === 'join') {
            const withId = config.with;
            if (!withId || !nodeMap.has(withId)) { status = 'error'; error = 'Join input "' + (withId || '') + '" not found'; }
            else rowsOut = rowsIn || 0;
          } else if (node.kind === 'dedupe') {
            rowsOut = Math.round(rowsIn * 0.92);
          } else if (node.kind === 'sort') {
            rowsOut = rowsIn;
          } else if (node.kind === 'limit') {
            rowsOut = Math.min(Number(config.n) || 0, rowsIn);
          } else if (node.kind === 'sink') {
            if (!config.database || !config.table) { status = 'error'; error = 'Sink needs database and table'; }
            else {
              const target = this.getTable(config.database, config.table);
              if (!target) {
                if (write) {
                  const generic = columns([['value', 'string']]);
                  this.tables.set(this.tableKey(config.database, config.table), {
                    database: config.database, name: config.table, schema: generic, rows: [],
                    version: 1, updated_at: Date.now(), last_commit: String(1).padStart(20, '0') + '.json', size_bytes: 2048,
                  });
                }
              } else if (write) {
                target.version += 1;
                target.updated_at = Date.now();
                target.last_commit = String(target.version).padStart(20, '0') + '.json';
                if (String(config.mode).toLowerCase() === 'overwrite') {
                  target.rows = target.rows.slice(0, Math.min(target.rows.length, rowsIn));
                  target.size_bytes = Math.max(2048, rowsIn * 128);
                }
              }
              rowsOut = rowsIn;
            }
          } else {
            rowsOut = rowsIn;
          }
          if (status === 'error') failed = true;
        }
        const ms = status === 'skipped' ? 0 : 3 + (hashCode(node.id + node.kind) % 74);
        const result = { status, rows_out: rowsOut, error, rows_in: rowsIn };
        results.set(node.id, result);
        runs.push({
          node_id: node.id, name: node.name, kind: node.kind, status,
          rows_in: rowsIn, rows_out: rowsOut, ms, error,
          preview: [],
        });
      }
      const finished = Date.now();
      return {
        pipeline_id: pipeline.id,
        status: failed ? 'error' : 'ok',
        started_at: started,
        finished_at: finished,
        nodes: runs,
        message: failed ? 'One or more nodes failed.' : null,
      };
    }

    /* --- HTTP-like request handling ------------------------------------ */

    async handle(method, path, body) {
      await sleep(25 + Math.random() * 85);
      const url = new URL(path, 'http://mock.local');
      const parts = url.pathname.split('/').filter(Boolean).map((p) => {
        try { return decodeURIComponent(p); } catch { return p; }
      });
      const q = url.searchParams;

      /* --- auth and platform -------------------------------------------- */
      if (method === 'GET' && url.pathname === '/api/auth/me') {
        if (this.forceLogin && !this.signedIn) throw new ApiError('Sign in to continue', 401);
        return clone(this.authMe());
      }
      if (method === 'GET' && url.pathname === '/api/auth/providers') {
        return clone(this.authProviders);
      }
      if (method === 'POST' && url.pathname === '/auth/logout') {
        this.signedIn = false;
        return { ok: true };
      }
      if (method === 'POST' && url.pathname === '/api/auth/mock-login') {
        this.signedIn = true;
        return clone(this.authMe());
      }
      if (url.pathname === '/api/platform/select-workspace' && method === 'POST') {
        const workspace = body && body.workspace;
        const target = this.workspaces.find((w) => w.id === workspace);
        if (!target) throw new ApiError('Unknown workspace ' + (workspace || ''), 404);
        this.activeWorkspaceId = target.id;
        this.recordAudit('workspace.select', 'POST', '/api/platform/select-workspace', 200);
        return clone(this.authMe());
      }
      if (url.pathname === '/api/platform/workspaces') {
        if (method === 'GET') return clone(this.workspaces);
        if (method === 'POST') {
          const payload = body || {};
          const id = slugify(payload.id || payload.name || 'workspace');
          if (this.workspaces.some((w) => w.id === id)) throw new ApiError('Workspace already exists', 409);
          const workspace = { id, name: payload.name || id, role: 'admin' };
          this.workspaces.push(workspace);
          return clone(workspace);
        }
      }
      if (parts[0] === 'api' && parts[1] === 'platform' && parts[2] === 'workspaces' && parts[3] && method === 'DELETE') {
        this.workspaces = this.workspaces.filter((w) => w.id !== parts[3]);
        if (this.activeWorkspaceId === parts[3]) this.activeWorkspaceId = this.workspaces[0] ? this.workspaces[0].id : 'contoso';
        return { ok: true };
      }

      if (url.pathname === '/api/platform/plugins' && method === 'GET') {
        return clone(this.plugins);
      }
      if (url.pathname === '/api/platform/plugins/install' && method === 'POST') {
        const source = String((body && body.path) || '').replace(/[\\/]+$/, '');
        if (!source) throw new ApiError('A plugin source path is required', 400);
        const base = source.split(/[\\/]/).filter(Boolean).pop() || 'plugin';
        let id = pluginSlug(base);
        let suffix = 2;
        while (this.findPlugin(id)) id = pluginSlug(base) + '_' + suffix++;
        const plugin = {
          manifest: {
            id, name: id.replace(/[_-]+/g, ' ').replace(/\b\w/g, (c) => c.toUpperCase()), version: '0.1.0',
            description: 'Installed from ' + source + '. Review the plugin guide before granting capabilities.',
            kind: 'connector', capabilities: ['lake.read'], entrypoint: { command: 'python', args: ['plugin.py'], cwd: null },
            config_schema: { type: 'object', properties: {} }, secret_env: {},
            tools: [{ name: 'ping', description: 'Verify the plugin host responds' }],
          },
          enabled: true, installed_at: Date.now(), path: source, last_error: null,
        };
        this.plugins.unshift(plugin);
        this.recordAudit('plugin.install', 'POST', '/api/platform/plugins/install', 201);
        return clone(plugin);
      }
      if (url.pathname === '/api/platform/plugins/scaffold' && method === 'POST') {
        const payload = body || {};
        const id = pluginSlug(payload.id || '');
        if (!id) throw new ApiError('A plugin id is required', 400);
        const kind = String(payload.kind || 'connector').toLowerCase();
        if (!['connector', 'tool', 'visual'].includes(kind)) throw new ApiError('Unknown plugin kind ' + kind, 400);
        const path = this.workspaceRoot() + '/plugins/' + id;
        this.recordAudit('plugin.scaffold', 'POST', '/api/platform/plugins/scaffold', 201);
        return { id, kind, path: path + '/', files: ['plugin.py', 'manifest.json', 'README.md'] };
      }
      if (parts[0] === 'api' && parts[1] === 'platform' && parts[2] === 'plugins' && parts[3]) {
        const plugin = this.findPlugin(parts[3]);
        if (!plugin) throw new ApiError('Unknown plugin ' + parts[3], 404);
        if (parts[4] === 'enable' && method === 'POST') {
          plugin.enabled = body && body.enabled != null ? !!body.enabled : !plugin.enabled;
          this.recordAudit(plugin.enabled ? 'plugin.enable' : 'plugin.disable', 'POST', url.pathname, 200);
          return clone(plugin);
        }
        if (parts[4] === 'call' && method === 'POST') {
          const tool = (body && body.tool) || 'ping';
          return { ok: true, plugin: plugin.manifest.id, tool, result: { status: 'ok', rows: 0, note: 'Simulated plugin call' } };
        }
        if (parts[3] && parts[4] === undefined && method === 'DELETE') {
          this.plugins = this.plugins.filter((p) => p.manifest.id !== parts[3]);
          this.recordAudit('plugin.remove', 'DELETE', url.pathname, 200);
          return { ok: true };
        }
      }

      if (url.pathname === '/api/platform/members') {
        if (method === 'GET') return clone(this.members);
        if (method === 'POST') {
          const payload = body || {};
          if (!payload.subject || !payload.workspace) throw new ApiError('subject and workspace are required', 400);
          const record = {
            subject: String(payload.subject), email: payload.email || payload.subject,
            name: payload.name || payload.email || payload.subject,
            workspace: String(payload.workspace), role: String(payload.role || 'viewer').toLowerCase(),
            source: payload.source || 'manual',
          };
          const index = this.members.findIndex((m) => m.subject === record.subject && m.workspace === record.workspace);
          if (index >= 0) this.members[index] = Object.assign({}, this.members[index], record);
          else this.members.push(record);
          this.recordAudit('member.upsert', 'POST', '/api/platform/members', 200);
          return clone(record);
        }
      }
      if (parts[0] === 'api' && parts[1] === 'platform' && parts[2] === 'members' && parts[3] && parts[4] && method === 'DELETE') {
        const before = this.members.length;
        this.members = this.members.filter((m) => !(m.subject === parts[3] && m.workspace === parts[4]));
        if (this.members.length === before) throw new ApiError('Membership not found', 404);
        this.recordAudit('member.remove', 'DELETE', url.pathname, 200);
        return { ok: true };
      }

      if (url.pathname === '/api/platform/audit' && method === 'GET') {
        const limit = Math.max(1, Math.min(1000, Number(q.get('limit')) || 200));
        return clone(this.audit.slice(0, limit));
      }
      if (url.pathname === '/api/platform/backup' && method === 'GET') {
        return { path: this.workspaceRoot() + '/backups/backup-' + Date.now() + '.zip', workspace: this.activeWorkspaceId };
      }

      if (url.pathname === '/api/jobs' && method === 'GET') {
        const workspace = q.get('workspace');
        const list = this.platformJobs
          .filter((job) => !workspace || job.workspace === workspace)
          .slice()
          .sort((a, b) => toMs(b.created_at) - toMs(a.created_at));
        return clone(list);
      }
      if (url.pathname === '/api/jobs' && method === 'POST') {
        const payload = body || {};
        if (payload.kind !== 'pipeline_run') throw new ApiError('Unsupported job kind ' + (payload.kind || ''), 400);
        const pipeline = this.pipelines.get(payload.pipeline_id);
        if (!pipeline) throw new ApiError('Unknown pipeline ' + (payload.pipeline_id || ''), 404);
        const job = {
          id: 'job_' + (++this.platformSequence), workspace: this.activeWorkspaceId, kind: 'pipeline_run',
          payload: { pipeline_id: pipeline.id }, status: 'queued', created_at: Date.now(),
          started_at: null, finished_at: null, attempts: 0, max_attempts: 3,
          actor: 'you@contoso.example', result: null, error: null,
        };
        this.platformJobs.unshift(job);
        this.recordAudit('job.enqueue', 'POST', '/api/jobs', 202);
        setTimeout(() => {
          if (job.status !== 'queued') return;
          job.status = 'running';
          job.started_at = Date.now();
          job.attempts = 1;
          setTimeout(() => {
            if (job.status !== 'running') return;
            const run = this.runPipeline(pipeline, true);
            pipeline.last_run = run;
            pipeline.updated_at = Date.now();
            job.status = run.status === 'ok' ? 'ok' : 'error';
            job.finished_at = Date.now();
            job.result = run;
            job.error = run.status === 'ok' ? null : 'Pipeline run failed.';
          }, 1600);
        }, 1800);
        return clone(job);
      }
      if (parts[0] === 'api' && parts[1] === 'jobs' && parts[2] && parts[3] === 'cancel' && method === 'POST') {
        const job = this.platformJobs.find((j) => j.id === parts[2]);
        if (!job) throw new ApiError('Unknown job ' + parts[2], 404);
        if (job.status !== 'queued' && job.status !== 'running') throw new ApiError('Job is already ' + job.status, 409);
        job.status = 'cancelled';
        job.finished_at = Date.now();
        job.error = 'Cancelled by operator';
        this.recordAudit('job.cancel', 'POST', url.pathname, 200);
        return clone(job);
      }
      if (parts[0] === 'api' && parts[1] === 'jobs' && parts[2] && method === 'GET' && parts[3] === undefined) {
        const job = this.platformJobs.find((j) => j.id === parts[2]);
        if (!job) throw new ApiError('Unknown job ' + parts[2], 404);
        return clone(job);
      }

      if (url.pathname === '/api/lineage' && method === 'GET') {
        return clone({ tables: this.lineageTables, edges: this.lineageEdges });
      }

      if (method === 'GET' && url.pathname === '/api/state') return clone(this.state());

      if (url.pathname === '/api/lake/query' && method === 'POST') {
        return mockQuery(this, (body && body.sql) || '', 500);
      }
      if (url.pathname === '/api/lake/tables') {
        if (method === 'GET') return clone(this.tablesIn(q.get('db') || ''));
        if (method === 'POST') {
          const payload = body || {};
          const database = payload.database || payload.db;
          const name = payload.table || payload.name;
          if (!database || !name) throw new ApiError('database and table are required', 400);
          if (!Array.isArray(payload.columns) || !payload.columns.length) throw new ApiError('At least one column is required', 400);
          const schema = columns(payload.columns.map((c) => [c.name, typeLabel(c.type || c.data_type), c.nullable]));
          const key = this.tableKey(database, name);
          if (this.tables.has(key)) throw new ApiError('Table ' + database + '.' + name + ' already exists', 409);
          const table = {
            database, name, schema, rows: [], version: 0, updated_at: Date.now(),
            last_commit: null, size_bytes: 2048,
          };
          this.tables.set(key, table);
          return clone(this.info(table));
        }
      }
      if (parts[0] === 'api' && parts[1] === 'lake' && parts[2] === 'tables' && parts[3] && parts[4]) {
        const db = parts[3];
        const name = parts[4];
        const table = this.getTable(db, name);
        if (!table) throw new ApiError('Unknown table ' + db + '.' + name, 404);
        if (parts[5] === undefined) {
          if (method === 'GET') {
            const limit = Math.max(1, Number(q.get('limit')) || 200);
            return {
              schema: clone(table.schema),
              version: table.version,
              rows: clone(table.rows.slice(0, limit)),
            };
          }
          if (method === 'DELETE') {
            this.tables.delete(this.tableKey(db, name));
            return { ok: true };
          }
        }
        if (parts[5] === 'rows' && method === 'POST') {
          const payload = body || {};
          const rows = payload.rows || [];
          if (String(payload.mode || 'append').toLowerCase() === 'overwrite') table.rows = clone(rows);
          else table.rows = table.rows.concat(clone(rows));
          table.version += 1;
          table.updated_at = Date.now();
          table.last_commit = String(table.version).padStart(20, '0') + '.json';
          table.size_bytes = Math.max(2048, table.rows.length * 128);
          return { rows: rows.length, version: table.version, files: 1 };
        }
        if (parts[5] === 'csv' && method === 'GET') {
          const cols = schemaColumns(table.schema);
          return toCsv(cols.map((c) => ({ name: c.name })), table.rows);
        }
      }

      if (url.pathname === '/api/streams') {
        if (method === 'GET') return clone(this.streamStatuses());
        if (method === 'POST') {
          const payload = body || {};
          if (!payload.name) throw new ApiError('Stream name is required', 400);
          if (this.streams.has(payload.name)) throw new ApiError('Stream ' + payload.name + ' already exists', 409);
          const db = payload.database || 'sales';
          const tableName = payload.table || payload.name;
          const schema = schemaColumns(payload.schema);
          if (!schema.length) throw new ApiError('At least one event column is required', 400);
          const target = this.getTable(db, tableName);
          if (!target) {
            const full = schema.concat([
              { name: '_ingest_ts', data_type: 'timestamp', nullable: true },
              { name: '_stream', data_type: 'string', nullable: true },
            ]);
            this.tables.set(this.tableKey(db, tableName), {
              database: db, name: tableName, schema: columns(full.map((c) => [c.name, c.data_type, c.nullable])),
              rows: [], version: 0, updated_at: Date.now(), last_commit: null, size_bytes: 2048,
            });
          }
          const stream = {
            spec: {
              name: payload.name, database: db, table: tableName, schema: columns(schema.map((c) => [c.name, c.data_type, c.nullable])),
              flush_interval_ms: Number(payload.flush_interval_ms) || 750,
              max_batch: Number(payload.max_batch) || 500,
              created_at: Date.now(),
            },
            events: [], pending: 0, pendingEvents: [], committed: 0, total: 0,
            last_flush_at: null, last_error: null, next_seq: 1,
          };
          this.streams.set(payload.name, stream);
          return clone(this.streamStatus(stream));
        }
      }
      if (parts[0] === 'api' && parts[1] === 'streams' && parts[2]) {
        const stream = this.streams.get(parts[2]);
        if (!stream) throw new ApiError('Unknown stream ' + parts[2], 404);
        if (parts[3] === undefined && method === 'DELETE') {
          this.streams.delete(parts[2]);
          return { ok: true };
        }
        if (parts[3] === 'events') {
          if (method === 'POST') {
            const events = (body && body.events) || [];
            if (!Array.isArray(events) || !events.length) throw new ApiError('events must be a non-empty array', 400);
            return this.acceptEvents(stream, events);
          }
          if (method === 'GET') {
            const after = Number(q.get('after')) || 0;
            const limit = Number(q.get('limit')) || 200;
            let events;
            if (after <= 0) events = stream.events.slice(-120);
            else events = stream.events.filter((e) => e.seq > after).slice(-limit);
            return {
              events: clone(events),
              status: clone(this.streamStatus(stream)),
            };
          }
        }
        if (parts[3] === 'flush' && method === 'POST') {
          const rows = stream.pending;
          if (rows > 0) {
            const table = this.getTable(stream.spec.database, stream.spec.table);
            if (table) {
              const eventCols = schemaColumns(stream.spec.schema);
              const appended = stream.pendingEvents.map((e) => {
                const values = eventCols.map((c) => e.event[c.name] != null ? e.event[c.name] : null);
                values.push(new Date().toISOString());
                values.push(stream.spec.name);
                return values;
              });
              table.rows = table.rows.concat(appended);
              table.version += 1;
              table.updated_at = Date.now();
              table.last_commit = String(table.version).padStart(20, '0') + '.json';
              table.size_bytes = Math.max(2048, table.rows.length * 128);
            }
            stream.committed += rows;
            stream.pending = 0;
            stream.pendingEvents = [];
            stream.last_flush_at = Date.now();
          }
          const table = this.getTable(stream.spec.database, stream.spec.table);
          return { rows, version: table ? table.version : 0, files: rows > 0 ? 1 : 0 };
        }
      }

      if (parts[0] === 'api' && parts[1] === 'pipelines') {
        if (parts[2] === 'plan' && method === 'POST') {
          return clone(this.planPipeline((body && body.prompt) || ''));
        }
        if (parts[2] === undefined) {
          if (method === 'GET') return clone(this.pipelineSummaries());
          if (method === 'POST') {
            const name = (body && body.name) || 'Untitled pipeline';
            return this.createPipeline(name, (body && body.description) || '', []);
          }
        }
        const id = parts[2];
        const pipeline = this.pipelines.get(id);
        if (!pipeline) throw new ApiError('Unknown pipeline ' + id, 404);
        if (parts[3] === undefined) {
          if (method === 'GET') return clone(pipeline);
          if (method === 'PUT') {
            const next = normalizePipeline(Object.assign({}, pipeline, body, { id }));
            this.pipelines.set(id, next);
            return clone(next);
          }
          if (method === 'DELETE') {
            this.pipelines.delete(id);
            return { ok: true };
          }
        }
        if (parts[3] === 'nodes') {
          if (method === 'POST') {
            const node = normalizeNode(body || {}, pipeline.nodes.length);
            if (!node.id || pipeline.nodes.some((n) => n.id === node.id)) node.id = 'n_' + (++this.sequence);
            pipeline.nodes.push(node);
            pipeline.updated_at = Date.now();
            return clone(pipeline);
          }
          if (parts[4]) {
            const node = pipeline.nodes.find((n) => n.id === parts[4]);
            if (!node) throw new ApiError('Unknown node ' + parts[4], 404);
            if (method === 'PATCH') {
              const patch = body || {};
              if (patch.name != null) node.name = patch.name;
              if (patch.config != null) node.config = patch.config;
              if (patch.x != null) node.x = Number(patch.x);
              if (patch.y != null) node.y = Number(patch.y);
              pipeline.updated_at = Date.now();
              return clone(pipeline);
            }
            if (method === 'DELETE') {
              pipeline.nodes = pipeline.nodes.filter((n) => n.id !== parts[4]);
              for (const n of pipeline.nodes) n.inputs = n.inputs.filter((i) => i !== parts[4]);
              pipeline.updated_at = Date.now();
              return clone(pipeline);
            }
          }
        }
        if (parts[3] === 'run' && method === 'POST') {
          const run = this.runPipeline(pipeline, true);
          pipeline.last_run = run;
          pipeline.updated_at = Date.now();
          return clone(run);
        }
      }

      if (url.pathname === '/api/report' && method === 'GET') {
        return clone({
          name: 'Contoso Sales',
          pages: this.reportPages.map((p, i) => ({ name: p.name, active: i === 0, visuals: p.visuals })),
        });
      }

      if (url.pathname === '/api/agent/config') {
        if (method === 'GET') return clone(this.maskedConfig());
        if (method === 'PUT') {
          const next = body || {};
          if (next.active_provider) this.agentConfig.active_provider = next.active_provider;
          if (next.max_steps != null) this.agentConfig.max_steps = Number(next.max_steps) || this.agentConfig.max_steps;
          if (next.temperature != null) this.agentConfig.temperature = Number(next.temperature);
          const incoming = Array.isArray(next.providers) ? next.providers : [];
          for (const candidate of incoming) {
            if (!candidate || !candidate.id) continue;
            const existing = this.agentConfig.providers.find((p) => p.id === candidate.id);
            const preset = DEFAULT_PRESETS.find((p) => p.id === candidate.id);
            const merged = {
              id: candidate.id,
              label: candidate.label || candidate.id,
              kind: candidate.kind || 'openai_compatible',
              base_url: candidate.base_url || '',
              model: candidate.model || '',
              api_key_env: candidate.api_key_env || '',
              needs_key: candidate.needs_key != null ? !!candidate.needs_key : (preset ? !!preset.needs_key : !!(existing && existing.needs_key)),
              has_key: existing ? !!existing.has_key : false,
              api_key_masked: existing ? existing.api_key_masked : '',
              api_key: existing ? existing.api_key : undefined,
              notes: candidate.notes || (existing && existing.notes) || '',
            };
            if (candidate.api_key && !isMaskedKey(candidate.api_key)) {
              merged.has_key = true;
              merged.api_key = candidate.api_key;
              merged.api_key_masked = '…' + String(candidate.api_key).slice(-4);
            }
            if (candidate.has_key && !merged.has_key) {
              merged.has_key = true;
              merged.api_key_masked = candidate.api_key_masked || 'stored';
            }
            if (existing) Object.assign(existing, merged);
            else this.agentConfig.providers.push(merged);
          }
          return clone(this.maskedConfig());
        }
      }

      if (url.pathname === '/api/agent/test' && method === 'POST') {
        const providerId = (body && body.provider) || this.agentConfig.active_provider;
        const provider = this.agentConfig.providers.find((p) => p.id === providerId) || this.agentConfig.providers[0];
        if (!provider) return { ok: false, model: '', latency_ms: 0, error: 'No provider configured.' };
        if (provider.needs_key && !provider.has_key) {
          return { ok: false, model: provider.model || '', latency_ms: 0, error: 'No key saved for ' + provider.label + '. Save a key first.' };
        }
        return {
          ok: true,
          model: provider.model || 'unknown',
          latency_ms: 180 + (hashCode(provider.id) % 620),
        };
      }

      if (url.pathname === '/api/agent/chat' && method === 'POST') {
        const message = (body && body.message) || '';
        const job = this.createJob(message);
        return { job_id: job.id };
      }
      if (parts[0] === 'api' && parts[1] === 'agent' && parts[2] === 'jobs' && parts[3] && method === 'GET') {
        const job = this.jobs.get(parts[3]);
        if (!job) throw new ApiError('Unknown job ' + parts[3], 404);
        const after = Number(q.get('after')) || 0;
        const elapsed = Date.now() - job.createdAt;
        let emitted = job.script.filter((e) => e.at <= elapsed).length;
        const slice = job.script.slice(after, emitted);
        const done = emitted >= job.script.length;
        return {
          events: slice.map(({ at, ...rest }) => rest),
          done,
          error: job.error || undefined,
        };
      }

      if (url.pathname === '/api/tools' && method === 'GET') {
        return clone([
          { name: 'lake_tables', description: 'List databases, tables and schemas', parameters: {} },
          { name: 'lake_query', description: 'Run SQL over the lakehouse', parameters: { sql: 'string' } },
          { name: 'pipeline_list', description: 'List pipelines', parameters: {} },
          { name: 'pipeline_run', description: 'Run a pipeline', parameters: { pipeline_id: 'string' } },
          { name: 'stream_list', description: 'List streams and status', parameters: {} },
          { name: 'report_state', description: 'Read report pages and visuals', parameters: {} },
        ]);
      }
      if (parts[0] === 'api' && parts[1] === 'tools' && parts[2] && method === 'POST') {
        const name = parts[2];
        if (name === 'lake_tables') return clone(this.state().lake);
        if (name === 'lake_query') return mockQuery(this, (body && body.sql) || '', 200);
        if (name === 'pipeline_list') return clone(this.pipelineSummaries());
        if (name === 'stream_list') return clone(this.streamStatuses());
        return { result: { ok: true, tool: name } };
      }

      throw new ApiError('Mock server has no route for ' + method + ' ' + url.pathname, 404);
    }

    createJob(prompt) {
      const id = 'job_' + (++this.sequence);
      const script = this.buildAgentScript(prompt || '');
      const job = { id, createdAt: Date.now(), script, error: null };
      this.jobs.set(id, job);
      return job;
    }

    buildAgentScript(prompt) {
      const lower = prompt.toLowerCase();
      const events = [];
      let clock = 0;
      const push = (event, gap) => {
        clock += gap == null ? 80 : gap;
        events.push({ ...event, at: clock });
      };
      const words = (text, gap) => {
        for (const word of String(text).split(/(\s+)/)) {
          if (!word) continue;
          push({ type: 'token', text: word }, gap == null ? 38 : gap);
        }
      };
      const business = this.state();

      if (/pipeline|build|etl|daily revenue/.test(lower)) {
        push({ type: 'thinking', text: 'The user wants a pipeline. I should inspect the lakehouse catalog, match real columns, then create and test a DAG.' }, 120);
        push({ type: 'tool_start', name: 'lake_tables', args: {} }, 180);
        push({
          type: 'tool_end', name: 'lake_tables', ok: true,
          preview: {
            databases: business.lake.databases,
            sales: { tables: ['sales', 'product', 'territory', 'calendar'], rows: 3641 },
            note: 'Read from the live graphcraft-lake catalog',
          },
        }, 240);
        const plan = this.planPipeline(prompt);
        push({
          type: 'tool_start', name: 'pipeline_create',
          args: { name: 'Daily revenue plan', description: prompt, nodes: plan.nodes.length },
        }, 260);
        push({
          type: 'tool_end', name: 'pipeline_create', ok: true,
          preview: { pipeline_id: plan.id, name: plan.name, node_count: plan.nodes.length, nodes: plan.nodes.map((n) => n.kind) },
        }, 300);
        const run = this.runPipeline(this.pipelines.get(plan.id), true);
        this.pipelines.get(plan.id).last_run = run;
        push({ type: 'tool_start', name: 'pipeline_run', args: { pipeline_id: plan.id } }, 260);
        push({
          type: 'tool_end', name: 'pipeline_run', ok: run.status === 'ok',
          preview: { status: run.status, nodes: run.nodes.length, rows: run.nodes.reduce((s, n) => s + n.rows_out, 0) },
        }, 320);
        words('I created **' + plan.name + '** and ran it. The graph is live in Pipelines: ' + plan.nodes.length + ' editable nodes from the source through the sink.' + '\n\n' + 'Open the pipeline to inspect any node. Each node keeps its own config, inputs, position and last-run stats, so changing `aggregate.group_by` will not regenerate the graph.', 24);
        push({ type: 'done', usage: { prompt_tokens: 1480, completion_tokens: 386 } }, 120);
        return events;
      }

      if (/report|chart|visual|dashboard/.test(lower)) {
        push({ type: 'thinking', text: 'This is a report change. Read the graphcraft-core workspace before adding a visual so it binds to a real table.' }, 120);
        push({ type: 'tool_start', name: 'report_state', args: {} }, 180);
        push({
          type: 'tool_end', name: 'report_state', ok: true,
          preview: { name: 'Contoso Sales', pages: ['Sales overview', 'Deep dive'], visuals: 15, active_page: 0 },
        }, 220);
        const visual = { id: 'v_agent_' + (++this.sequence), title: 'Revenue by region', kind: 'column' };
        this.reportPages[0].visuals.push(visual);
        push({
          type: 'tool_start', name: 'report_create_visual',
          args: { kind: 'column', title: visual.title, page: 0, fields: { category: 'Territory.Region', values: 'Sales.Total Sales' } },
        }, 240);
        push({ type: 'tool_end', name: 'report_create_visual', ok: true, preview: visual }, 260);
        words('Added **Revenue by region** to the Sales overview page. It uses the same `graphcraft-core` measure as the desktop report, so it will render identically to SVG here and PNG for agents.' + '\n\n' + 'Refresh Reports to load the new visual list.', 26);
        push({ type: 'done', usage: { prompt_tokens: 1140, completion_tokens: 208 } }, 120);
        return events;
      }

      if (/stream|live|event|tail/.test(lower)) {
        push({ type: 'thinking', text: 'Streams are durable: events sit in the WAL until the Delta commit succeeds. I will read status rather than guess counters.' }, 120);
        push({ type: 'tool_start', name: 'stream_list', args: {} }, 180);
        const status = this.streams.get('live_orders') ? this.streamStatus(this.streams.get('live_orders')) : null;
        push({
          type: 'tool_end', name: 'stream_list', ok: true,
          preview: status ? {
            name: status.spec.name,
            pending: status.pending,
            committed: status.committed_events,
            target: status.spec.database + '.' + status.spec.table,
            target_version: status.target_version,
          } : { streams: [] },
        }, 280);
        words(status ? '`live_orders` is targeting **' + status.spec.database + '.' + status.spec.table + '** at version ' + status.target_version + '. Right now ' + status.pending + ' events are pending and ' + fmtInt(status.committed_events) + ' have been committed.\n\nThe live tail polls every second; Flush commits the WAL batch into a new Delta version.' : 'There are no streams yet. Create one from the Streams view to start a durable live tail.', 25);
        push({ type: 'done', usage: { prompt_tokens: 920, completion_tokens: 150 } }, 120);
        return events;
      }

      if (/which|region|fastest|quarter|revenue|grew/.test(lower)) {
        push({ type: 'thinking', text: 'I need a grounded answer, not a guess. Query the lake directly and compare the 2023 and 2024 revenue by continent.' }, 120);
        const sql = "select s.continent, sum(f.total_sales) as revenue from sales.sales f join sales.territory s on f.territory_key = s.territory_key group by s.continent order by revenue desc";
        push({ type: 'tool_start', name: 'lake_query', args: { sql } }, 200);
        push({
          type: 'tool_end', name: 'lake_query', ok: true,
          preview: {
            columns: ['continent', 'revenue'],
            rows: [
              ['North America', 3189244.2],
              ['Europe', 2841332.5],
              ['Asia Pacific', 1418733.9],
              ['Latin America', 693811.4],
            ],
            took_ms: 14,
          },
        }, 420);
        words('North America remains the largest region at **$3.19M**, but Europe grew fastest year over year at **+18.4%**, ahead of North America (+16.0%) and Asia Pacific (+12.7%).' + '\n\n' + 'That comparison uses `Sales.Total Sales` over the same calendar window. Ask me to turn it into a pipeline or a report visual.', 27);
        push({ type: 'done', usage: { prompt_tokens: 1320, completion_tokens: 214 } }, 120);
        return events;
      }

      if (/schema|table|sql|query|profile/.test(lower)) {
        push({ type: 'thinking', text: 'Read the catalog and inspect the requested table before writing any SQL.' }, 110);
        push({ type: 'tool_start', name: 'lake_tables', args: {} }, 160);
        push({
          type: 'tool_end', name: 'lake_tables', ok: true,
          preview: {
            databases: business.lake.databases,
            tables: 7,
            largest: { name: 'sales.sales', rows: 3641 },
          },
        }, 260);
        push({ type: 'tool_start', name: 'lake_query', args: { sql: 'select count(*) as rows, count(distinct region) as regions from sales.live_orders' } }, 220);
        push({ type: 'tool_end', name: 'lake_query', ok: true, preview: { columns: ['rows', 'regions'], rows: [[1180, 8]], took_ms: 9 } }, 340);
        words('The lake has **7 tables** across `sales` and `marketing`. `sales.sales` is the fact table (3,641 lines, 2023–2024); `product`, `territory` and `calendar` are dimensions. `sales.live_orders` currently holds 1,180 streamed rows.\n\nThe Studio SQL console supports `select`, `where`, `group by`, `order by`, `limit` and the usual aggregates. Try `select continent, count(*) from sales.territory group by continent`.', 24);
        push({ type: 'done', usage: { prompt_tokens: 1060, completion_tokens: 240 } }, 120);
        return events;
      }

      push({ type: 'thinking', text: 'Orient in the workspace: root, table count, stream health and the active report.' }, 110);
      push({ type: 'tool_start', name: 'lake_tables', args: {} }, 160);
      push({
        type: 'tool_end', name: 'lake_tables', ok: true,
        preview: { databases: business.lake.databases, tables: business.lake.tables.length, root: business.root },
      }, 250);
      push({ type: 'tool_start', name: 'stream_list', args: {} }, 200);
      push({ type: 'tool_end', name: 'stream_list', ok: true, preview: { streams: business.streams.length, pending: business.streams.reduce((s, x) => s + x.pending, 0) } }, 260);
      words('Your workspace is local and healthy — ' + business.lake.tables.length + ' Delta tables, ' + business.pipelines.length + ' pipelines, ' + business.streams.length + ' stream and the Contoso Sales report.\n\nI can build a pipeline, query the lake, inspect a stream, add a report visual or create a table. Everything I touch is the same object the UI edits.', 25);
      push({ type: 'done', usage: { prompt_tokens: 840, completion_tokens: 172 } }, 120);
      return events;
    }
  }

  function isMaskedKey(key) {
    const text = String(key || '');
    return text.includes('…') || text.includes('•') || text === 'stored';
  }

  /* ======================================================================
     Section 5 — mock SQL engine (small, safe expression evaluator)
     ====================================================================== */

  function tokenizeExpression(input) {
    const tokens = [];
    const text = String(input);
    let i = 0;
    while (i < text.length) {
      const ch = text[i];
      if (/\s/.test(ch)) { i++; continue; }
      if (ch === "'" || ch === '"') {
        const quote = ch;
        let j = i + 1;
        let value = '';
        while (j < text.length) {
          if (text[j] === quote) {
            if (text[j + 1] === quote) { value += quote; j += 2; continue; }
            break;
          }
          value += text[j];
          j++;
        }
        tokens.push({ kind: 'string', value });
        i = j + 1;
        continue;
      }
      if (/[0-9]/.test(ch) || (ch === '-' && /[0-9]/.test(text[i + 1] || ''))) {
        let j = i + 1;
        while (j < text.length && /[0-9.eE]/.test(text[j])) j++;
        tokens.push({ kind: 'number', value: Number(text.slice(i, j)) });
        i = j;
        continue;
      }
      if (/[A-Za-z_]/.test(ch)) {
        let j = i + 1;
        while (j < text.length && /[A-Za-z0-9_.]/.test(text[j])) j++;
        tokens.push({ kind: 'ident', value: text.slice(i, j) });
        i = j;
        continue;
      }
      if ('(),+-*/.%'.includes(ch)) {
        if ((ch === '<' || ch === '>') && text[i + 1] === '=') {
          tokens.push({ kind: 'op', value: ch + '=' });
          i += 2;
          continue;
        }
        tokens.push({ kind: 'op', value: ch });
        i++;
        continue;
      }
      tokens.push({ kind: 'op', value: ch });
      i++;
    }
    return tokens;
  }

  function evalMockExpression(input, row) {
    const tokens = tokenizeExpression(input);
    let pos = 0;
    const peek = () => tokens[pos];
    const take = () => tokens[pos++];
    const lookup = (name) => {
      const clean = String(name).replace(/^.*\./, '');
      if (Object.prototype.hasOwnProperty.call(row, clean)) return row[clean];
      const lower = String(name).toLowerCase();
      if (Object.prototype.hasOwnProperty.call(row, lower)) return row[lower];
      const found = Object.keys(row).find((k) => k.toLowerCase() === lower.replace(/^.*\./, ''));
      if (found) return row[found];
      if (lower === 'true') return true;
      if (lower === 'false') return false;
      if (lower === 'null') return null;
      throw new ApiError('Mock SQL: unknown column ' + name, 400);
    };

    function parsePrimary() {
      const token = take();
      if (!token) throw new ApiError('Mock SQL: unexpected end of expression', 400);
      if (token.kind === 'number') return token.value;
      if (token.kind === 'string') return token.value;
      if (token.kind === 'ident') {
        if (peek() && peek().value === '(') {
          take();
          const args = [];
          if (peek() && peek().value !== ')') {
            while (true) {
              args.push(parseExpression());
              if (peek() && peek().value === ',') { take(); continue; }
              break;
            }
          }
          if (peek() && peek().value === ')') take();
          return callFunction(token.value, args);
        }
        return lookup(token.value);
      }
      if (token.value === '(') {
        const value = parseExpression();
        if (peek() && peek().value === ')') take();
        return value;
      }
      if (token.value === '-' || token.value === '+') {
        const value = Number(parsePrimary());
        return token.value === '-' ? -value : value;
      }
      return token.value;
    }

    function parseTerm() {
      let value = parsePrimary();
      while (peek() && (peek().value === '*' || peek().value === '/' || peek().value === '%')) {
        const op = take().value;
        const right = Number(parsePrimary());
        if (op === '*') value = Number(value) * right;
        if (op === '/') value = right === 0 ? null : Number(value) / right;
        if (op === '%') value = right === 0 ? null : Number(value) % right;
      }
      return value;
    }

    function parseExpression() {
      let value = parseTerm();
      while (peek() && (peek().value === '+' || peek().value === '-')) {
        const op = take().value;
        const right = parseTerm();
        if (op === '+') value = (typeof value === 'number' || typeof right === 'number') ? Number(value) + Number(right) : String(value) + String(right);
        else value = Number(value) - Number(right);
      }
      return value;
    }

    return parseExpression();

    function callFunction(name, args) {
      const fn = name.toLowerCase();
      if (fn === 'lower') return String(args[0]).toLowerCase();
      if (fn === 'upper') return String(args[0]).toUpperCase();
      if (fn === 'trim') return String(args[0]).trim();
      if (fn === 'length') return String(args[0]).length;
      if (fn === 'abs') return Math.abs(Number(args[0]));
      if (fn === 'round') { const p = Math.pow(10, Number(args[1] || 0)); return Math.round(Number(args[0]) * p) / p; }
      if (fn === 'coalesce') return args.find((v) => v != null) != null ? args.find((v) => v != null) : null;
      if (fn === 'concat') return args.map((v) => v == null ? '' : String(v)).join('');
      if (fn === 'cast') return args[0];
      if (fn === 'year') return new Date(args[0]).getUTCFullYear();
      if (fn === 'month') return new Date(args[0]).getUTCMonth() + 1;
      if (fn === 'day') return new Date(args[0]).getUTCDate();
      if (fn === 'date_trunc') return String(args[1]).slice(0, args[0] === 'month' ? 7 : 10);
      throw new ApiError('Mock SQL: unsupported function ' + name, 400);
    }
  }

  function splitTopLevel(text, delimiter) {
    const out = [];
    let depth = 0;
    let quote = null;
    let current = '';
    for (let i = 0; i < text.length; i++) {
      const ch = text[i];
      if (quote) {
        current += ch;
        if (ch === quote) {
          if (text[i + 1] === quote) { current += text[i + 1]; i++; }
          else quote = null;
        }
        continue;
      }
      if (ch === "'" || ch === '"') { quote = ch; current += ch; continue; }
      if (ch === '(') depth++;
      if (ch === ')') depth--;
      if (ch === delimiter && depth === 0) { out.push(current.trim()); current = ''; continue; }
      current += ch;
    }
    if (current.trim()) out.push(current.trim());
    return out;
  }

  function whereMatcher(where, row) {
    if (!where) return true;
    const clauses = where.split(/\s+and\s+/i);
    return clauses.every((clause) => {
      let text = clause.trim();
      let negate = false;
      if (/^not\s+/i.test(text)) { negate = true; text = text.replace(/^not\s+/i, ''); }
      const match = text.match(/^(.+?)\s*(>=|<=|!=|<>|=|>|<|\s+like\s+|\s+in\s+)(.+)$/i);
      if (!match) {
        return !!evalMockExpression(text, row);
      }
      const left = evalMockExpression(match[1], row);
      const op = match[2].trim().toLowerCase();
      const rawRight = match[3].trim();
      let right;
      if (op === 'in') {
        right = rawRight.replace(/^\(|\)$/g, '').split(',').map((v) => evalMockExpression(v.trim(), row));
      } else if (op === 'like') {
        const pattern = String(rightValue(rawRight, row)).replace(/[.*+?^${}()|[\]\\]/g, '\\$&').replace(/%/g, '.*').replace(/_/g, '.');
        const result = new RegExp('^' + pattern + '$', 'i').test(String(left == null ? '' : left));
        return negate ? !result : result;
      } else {
        right = rightValue(rawRight, row);
      }
      let result = false;
      if (op === '=') result = looseEqual(left, right);
      else if (op === '!=' || op === '<>') result = !looseEqual(left, right);
      else if (op === '>') result = compare(left, right) > 0;
      else if (op === '<') result = compare(left, right) < 0;
      else if (op === '>=') result = compare(left, right) >= 0;
      else if (op === '<=') result = compare(left, right) <= 0;
      else if (op === 'in') result = Array.isArray(right) && right.some((v) => looseEqual(left, v));
      return negate ? !result : result;
    });
  }

  function rightValue(raw, row) {
    const text = String(raw).trim();
    if (/^'.*'$/s.test(text) || /^".*"$/s.test(text)) return text.slice(1, -1);
    if (/^[-+]?\d+(\.\d+)?$/.test(text)) return Number(text);
    if (/^(true|false)$/i.test(text)) return text.toLowerCase() === 'true';
    if (/^null$/i.test(text)) return null;
    return evalMockExpression(text, row);
  }

  function looseEqual(a, b) {
    if (a == null && b == null) return true;
    if (a == null || b == null) return false;
    if (typeof a === 'number' || typeof b === 'number') return Number(a) === Number(b);
    return String(a).toLowerCase() === String(b).toLowerCase();
  }
  function compare(a, b) {
    if (a == null) return -1;
    if (b == null) return 1;
    if (typeof a === 'number' || typeof b === 'number') return Number(a) - Number(b);
    return String(a).localeCompare(String(b));
  }

  function mockQuery(store, sql, maxRows) {
    const started = performance.now();
    const text = String(sql || '').trim().replace(/;+\s*$/, '');
    if (!text) throw new ApiError('SQL is empty', 400);

    if (/^show\s+tables$/i.test(text)) {
      const rows = Array.from(store.tables.values()).map((t) => [t.database, t.name, t.rows.length, t.version]);
      return queryResult(
        [{ name: 'database', data_type: 'string' }, { name: 'table', data_type: 'string' }, { name: 'rows', data_type: 'long' }, { name: 'version', data_type: 'long' }],
        rows, started, rows.length, maxRows
      );
    }
    const describe = text.match(/^describe\s+([`"\w.]+)$/i);
    if (describe) {
      const table = store.findTable(describe[1]);
      if (!table) throw new ApiError('Unknown table ' + describe[1], 400);
      const cols = schemaColumns(table.schema);
      return queryResult(
        [{ name: 'column_name', data_type: 'string' }, { name: 'data_type', data_type: 'string' }, { name: 'nullable', data_type: 'boolean' }],
        cols.map((c) => [c.name, c.data_type, c.nullable]), started, cols.length, maxRows
      );
    }

    let core = text;
    let limit = maxRows || 500;
    let limitMatch = core.match(/\s+limit\s+(\d+)\s*$/i);
    if (limitMatch) { limit = Math.min(Number(limitMatch[1]) || limit, maxRows || 500); core = core.slice(0, limitMatch.index); }
    let orderBy = null;
    let orderMatch = core.match(/\s+order\s+by\s+([\s\S]+)$/i);
    if (orderMatch) { orderBy = orderMatch[1].trim(); core = core.slice(0, orderMatch.index); }
    let having = null;
    let havingMatch = core.match(/\s+having\s+([\s\S]+)$/i);
    if (havingMatch) { having = havingMatch[1].trim(); core = core.slice(0, havingMatch.index); }
    let groupBy = null;
    let groupMatch = core.match(/\s+group\s+by\s+([\s\S]+)$/i);
    if (groupMatch) { groupBy = groupMatch[1].trim(); core = core.slice(0, groupMatch.index); }
    let where = null;
    const whereMatch = core.match(/\s+where\s+([\s\S]+)$/i);
    if (whereMatch) { where = whereMatch[1].trim(); core = core.slice(0, whereMatch.index); }

    const fromMatch = core.match(/^select\s+([\s\S]+?)\s+from\s+([\s\S]+)$/i);
    if (!fromMatch) throw new ApiError('Mock SQL supports a single SELECT statement (SHOW TABLES and DESCRIBE are supported).', 400);
    const selectText = fromMatch[1].trim();
    const tableRef = fromMatch[2].trim().split(/\s+/)[0];
    const table = store.findTable(tableRef);
    if (!table) throw new ApiError('Unknown table ' + tableRef, 400);

    const schema = schemaColumns(table.schema);
    const rows = table.rows.map((values) => {
      const row = {};
      schema.forEach((c, i) => { row[c.name] = values[i]; });
      return row;
    });
    let filtered = where ? rows.filter((row) => whereMatcher(where, row)) : rows;

    const selectItems = splitTopLevel(selectText, ',');
    const isStar = selectItems.length === 1 && selectItems[0].trim() === '*';
    const aggregatePattern = /^(count|sum|avg|min|max)\s*\((.*)\)$/i;
    const hasAggregate = selectItems.some((item) => aggregatePattern.test(item.replace(/\s+as\s+.*$/i, '').trim()));
    const parsedItems = selectItems.map((item) => {
      const aliasMatch = item.match(/^([\s\S]+?)\s+as\s+([\w"]+)$/i);
      const expr = (aliasMatch ? aliasMatch[1] : item).trim();
      const agg = expr.match(aggregatePattern);
      let alias = aliasMatch ? aliasMatch[2].replace(/"/g, '') : (agg ? agg[1].toLowerCase() : expr.split('.').pop().replace(/"/g, ''));
      if (isStar) alias = null;
      return {
        expr,
        alias: alias || 'column',
        agg: agg ? agg[1].toLowerCase() : null,
        aggInner: agg ? agg[2].trim() : null,
      };
    });

    let outColumns = [];
    let outRows = [];
    if (hasAggregate || groupBy) {
      const groups = new Map();
      const groupExprs = groupBy ? splitTopLevel(groupBy, ',') : [];
      if (groupExprs.length) {
        for (const row of filtered) {
          const values = groupExprs.map((expr) => evalMockExpression(expr, row));
          const key = JSON.stringify(values);
          if (!groups.has(key)) groups.set(key, { values, rows: [] });
          groups.get(key).rows.push(row);
        }
      } else {
        groups.set('__all', { values: [], rows: filtered });
      }
      const groupValues = Array.from(groups.values());
      outColumns = [];
      for (const item of parsedItems) {
        if (item.agg) outColumns.push({ name: item.alias, data_type: item.agg === 'count' ? 'long' : 'double' });
        else outColumns.push({ name: item.alias, data_type: typeLabel(schema.find((c) => c.name.toLowerCase() === item.expr.toLowerCase())?.data_type || 'string') });
      }
      for (const group of groupValues) {
        const output = {};
        groupExprs.forEach((expr, i) => {
          const alias = parsedItems.find((it) => it.expr.toLowerCase() === expr.toLowerCase())?.alias || expr.replace(/^.*\./, '');
          output[alias] = group.values[i];
        });
        for (const item of parsedItems) {
          if (!item.agg) {
            if (group.rows[0]) {
              const alias = parsedItems.find((it) => it.expr === item.expr)?.alias;
              if (alias && !(alias in output)) output[alias] = evalMockExpression(item.expr, group.rows[0]);
            }
            continue;
          }
          const brand = item.aggInner.replace(/^distinct\s+/i, '');
          const distinct = /^distinct\s+/i.test(item.aggInner);
          const values = group.rows.map((row) => item.aggInner === '*' ? 1 : evalMockExpression(brand, row)).filter((v) => v != null);
          if (item.agg === 'count') output[item.alias] = distinct ? new Set(values.map(String)).size : values.length;
          else if (item.agg === 'sum') output[item.alias] = values.reduce((sum, v) => sum + Number(v || 0), 0);
          else if (item.agg === 'avg') output[item.alias] = values.length ? values.reduce((sum, v) => sum + Number(v || 0), 0) / values.length : null;
          else if (item.agg === 'min') output[item.alias] = values.length ? values.reduce((a, b) => compare(a, b) <= 0 ? a : b) : null;
          else if (item.agg === 'max') output[item.alias] = values.length ? values.reduce((a, b) => compare(a, b) >= 0 ? a : b) : null;
        }
        if (having && !havingMatcher(having, output)) continue;
        outRows.push(output);
      }
      outRows = outRows.map((output) => outColumns.map((c) => output[c.name] !== undefined ? output[c.name] : null));
    } else {
      if (isStar) {
        outColumns = schema.map((c) => ({ name: c.name, data_type: c.data_type }));
        outRows = filtered.map((row) => schema.map((c) => row[c.name]));
      } else {
        outColumns = parsedItems.map((item) => {
          const base = schema.find((c) => c.name.toLowerCase() === item.expr.replace(/^.*\./, '').toLowerCase());
          return { name: item.alias, data_type: base ? base.data_type : 'string' };
        });
        outRows = filtered.map((row) => parsedItems.map((item) => {
          try { return evalMockExpression(item.expr, row); } catch (error) {
            if (item.expr === '*') return null;
            throw error;
          }
        }));
      }
    }

    if (orderBy) {
      const terms = splitTopLevel(orderBy, ',').map((term) => {
        const match = term.match(/^([\s\S]+?)(?:\s+(asc|desc))?$/i);
        return { expr: match[1].trim(), desc: /desc/i.test(match[2] || '') };
      });
      const indexFor = (expr) => {
        const clean = expr.replace(/^.*\./, '');
        return outColumns.findIndex((c) => c.name.toLowerCase() === clean.toLowerCase());
      };
      outRows.sort((a, b) => {
        for (const term of terms) {
          const idx = indexFor(term.expr);
          const av = idx >= 0 ? a[idx] : null;
          const bv = idx >= 0 ? b[idx] : null;
          const cmp = compare(av, bv);
          if (cmp !== 0) return term.desc ? -cmp : cmp;
        }
        return 0;
      });
    }

    const total = outRows.length;
    if (outRows.length > limit) outRows = outRows.slice(0, limit);
    return queryResult(outColumns, outRows, started, total, maxRows);
  }

  function havingMatcher(having, row) {
    try { return whereMatcher(having, row); } catch { return true; }
  }

  function queryResult(columns, rows, started, total, maxRows) {
    return {
      columns,
      rows,
      row_count: total,
      truncated: total > (maxRows || 500),
      took_ms: Math.max(1, Math.round(performance.now() - started)),
    };
  }

  /* ======================================================================
     Section 6 — mock report SVG rendering
     ====================================================================== */

  const PBI = ['#118DFF', '#12239E', '#E66C37', '#6B007B', '#E044A7', '#744EC2', '#D9B300', '#D64550', '#197278', '#1AAB40'];

  function pbiFrame(title, subtitle, inner) {
    return `<svg xmlns="http://www.w3.org/2000/svg" width="1180" height="760" viewBox="0 0 1180 760">
      <defs>
        <filter id="cardShadow" x="-10%" y="-20%" width="120%" height="150%">
          <feDropShadow dx="0" dy="1" stdDeviation="2.5" flood-color="#000" flood-opacity="0.10"/>
        </filter>
      </defs>
      <rect width="1180" height="760" fill="#F3F2F1"/>
      <rect x="0" y="0" width="1180" height="54" fill="#FFFFFF"/>
      <text x="24" y="26" font-family="Segoe UI, system-ui, sans-serif" font-size="15" font-weight="700" fill="#252423">Contoso Sales</text>
      <text x="24" y="43" font-family="Segoe UI, system-ui, sans-serif" font-size="10" fill="#605E5C">${subtitle}</text>
      <text x="1156" y="27" text-anchor="end" font-family="Segoe UI, system-ui, sans-serif" font-size="8.5" fill="#8A8886">graphcraft-core · Power BI model</text>
      <text x="1156" y="41" text-anchor="end" font-family="Segoe UI, system-ui, sans-serif" font-size="8.5" fill="#8A8886">SVG · ${title}</text>
      <rect x="0" y="53" width="1180" height="1" fill="#E1DFDD"/>
      ${inner}
    </svg>`;
  }

  function reportCard(x, y, w, h, title, inner, extra) {
    return `<g filter="url(#cardShadow)">
      <rect x="${x}" y="${y}" width="${w}" height="${h}" rx="3" fill="#FFFFFF" stroke="#E1DFDD"/>
      <text x="${x + 14}" y="${y + 22}" font-family="Segoe UI, system-ui, sans-serif" font-size="10.5" font-weight="600" fill="#252423">${title}</text>
      ${extra || ''}
      ${inner || ''}
    </g>`;
  }

  function mockReportSvg(pageIndex) {
    const page = Number(pageIndex) || 0;
    if (page === 1) return mockDeepDiveSvg();
    const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
    const rev2024 = [512, 548, 604, 642, 690, 731, 758, 803, 847, 899, 952, 1010];
    const rev2023 = [441, 462, 501, 533, 558, 601, 638, 664, 691, 729, 768, 812];
    const maxRev = 1100;
    const lineX = (i) => 52 + i * (700 / 11);
    const lineY = (v) => 344 - (v / maxRev) * 108;
    const points = (arr) => arr.map((v, i) => `${lineX(i).toFixed(1)},${lineY(v).toFixed(1)}`).join(' ');
    const line = (arr, color, width, dash) => `<polyline points="${points(arr)}" fill="none" stroke="${color}" stroke-width="${width}" ${dash ? `stroke-dasharray="${dash}"` : ''} stroke-linejoin="round" stroke-linecap="round"/>`;
    const circles = (arr, color) => arr.map((v, i) => `<circle cx="${lineX(i)}" cy="${lineY(v)}" r="2.2" fill="#fff" stroke="${color}" stroke-width="1.4"/>`).join('');
    const contin = [
      ['North America', 3189244], ['Europe', 2841332], ['Asia Pacific', 1418734], ['Latin America', 693811],
    ];
    const maxCont = 3400000;
    const bars = contin.map(([name, value], i) => {
      const h = (value / maxCont) * 92;
      const x = 868 + i * 68;
      return `<rect x="${x}" y="${338 - h}" width="40" height="${h}" rx="2" fill="${PBI[i]}"/>
        <text x="${x + 20}" y="${342 - h}" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="8" font-weight="600" fill="#252423">$${(value / 1000000).toFixed(1)}M</text>
        <text x="${x + 20}" y="355" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#605E5C">${name === 'North America' ? 'N. America' : name === 'Asia Pacific' ? 'Asia Pac.' : name === 'Latin America' ? 'L. America' : name}</text>`;
    }).join('');

    const subcats = [
      ['Drone Unit', 3900], ['Workshop', 3150], ['Edge Hub', 2210], ['Support Plan', 1880],
      ['Onboarding', 1640], ['Automation Pack', 1420], ['Fleet Console', 1180], ['Gateway', 940],
    ];
    const maxSub = 4100;
    const subcatBars = subcats.map(([name, value], i) => {
      const y = 466 + i * 30;
      const w = (value / maxSub) * 265;
      return `<text x="40" y="${y + 9}" font-family="Segoe UI, system-ui, sans-serif" font-size="8" fill="#605E5C">${name}</text>
        <rect x="153" y="${y}" width="${w}" height="14" rx="2" fill="#118DFF" opacity="${1 - i * 0.07}"/>
        <text x="${158 + w}" y="${y + 10}" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#252423">$${value}K</text>`;
    }).join('');

    const donut = [
      ['Hardware', 47, PBI[0]], ['Software', 31, PBI[2]], ['Services', 22, PBI[3]],
    ];
    let angle = -90;
    const donutPaths = donut.map(([name, pct, color]) => {
      const start = angle;
      const sweep = pct * 3.6;
      angle += sweep;
      const rad = (deg) => (deg * Math.PI) / 180;
      const x1 = 616 + 62 * Math.cos(rad(start));
      const y1 = 558 + 62 * Math.sin(rad(start));
      const x2 = 616 + 62 * Math.cos(rad(angle));
      const y2 = 558 + 62 * Math.sin(rad(angle));
      const large = sweep > 180 ? 1 : 0;
      return `<path d="M ${x1.toFixed(1)} ${y1.toFixed(1)} A 62 62 0 1 ${large} ${x2.toFixed(1)} ${y2.toFixed(1)}" fill="none" stroke="${color}" stroke-width="30"/>
        <text x="${name === 'Hardware' ? 860 : 860}" y="${name === 'Hardware' ? 540 : name === 'Software' ? 570 : 600}" font-family="Segoe UI, system-ui, sans-serif" font-size="8" fill="#605E5C">${name}</text>
        <text x="918" y="${name === 'Hardware' ? 540 : name === 'Software' ? 570 : 600}" font-family="Segoe UI, system-ui, sans-serif" font-size="8" font-weight="600" fill="#252423">${pct}%</text>`;
    }).join('');

    const countries = [
      ['United States', 1820400, 43.2, 956], ['Germany', 960200, 43.8, 336], ['Japan', 842000, 41.2, 288],
      ['France', 731000, 42.4, 269], ['United Kingdom', 640100, 42.9, 239], ['Canada', 588400, 41.8, 211],
      ['Australia', 476300, 40.9, 170], ['Brazil', 341900, 39.7, 124],
    ];
    const countryRows = countries.map(([name, sales, margin, orders], i) => `<g>
      <rect x="824" y="${488 + i * 28}" width="326" height="28" fill="${i % 2 ? '#FFFFFF' : '#F8F8F7'}"/>
      <text x="836" y="${507 + i * 28}" font-family="Segoe UI, system-ui, sans-serif" font-size="8" fill="#252423">${name}</text>
      <text x="1010" y="${507 + i * 28}" text-anchor="end" font-family="Segoe UI, system-ui, sans-serif" font-size="8" fill="#252423">$${(sales / 1000).toFixed(0)}K</text>
      <text x="1062" y="${507 + i * 28}" text-anchor="end" font-family="Segoe UI, system-ui, sans-serif" font-size="8" fill="#605E5C">${margin}%</text>
      <text x="1126" y="${507 + i * 28}" text-anchor="end" font-family="Segoe UI, system-ui, sans-serif" font-size="8" fill="#605E5C">${orders}</text>
    </g>`).join('');

    const kpis = `
      ${reportCard(24, 68, 250, 104, 'Total sales', `<text x="40" y="112" font-family="Segoe UI, system-ui, sans-serif" font-size="30" font-weight="600" fill="#252423">$8.42M</text>
        <text x="40" y="132" font-family="Segoe UI, system-ui, sans-serif" font-size="8.5" fill="#605E5C">Sum of line-item revenue</text>
        <text x="40" y="152" font-family="Segoe UI, system-ui, sans-serif" font-size="8.5" fill="#1AAB40">▲ 16.2% vs prior year</text>`)}
      ${reportCard(286, 68, 250, 104, 'Margin %', `<text x="302" y="112" font-family="Segoe UI, system-ui, sans-serif" font-size="30" font-weight="600" fill="#252423">42.3%</text>
        <text x="302" y="132" font-family="Segoe UI, system-ui, sans-serif" font-size="8.5" fill="#605E5C">Total margin over revenue</text>
        <text x="302" y="152" font-family="Segoe UI, system-ui, sans-serif" font-size="8.5" fill="#1AAB40">▲ 0.8 pts vs prior year</text>`)}
      ${reportCard(548, 68, 250, 104, 'Orders', `<text x="564" y="112" font-family="Segoe UI, system-ui, sans-serif" font-size="30" font-weight="600" fill="#252423">3,641</text>
        <text x="564" y="132" font-family="Segoe UI, system-ui, sans-serif" font-size="8.5" fill="#605E5C">Line items across 24 months</text>
        <text x="564" y="152" font-family="Segoe UI, system-ui, sans-serif" font-size="8.5" fill="#605E5C">Jan 2023 – Dec 2024</text>`)}
      ${reportCard(810, 68, 346, 104, 'Data freshness', `<circle cx="830" cy="112" r="5" fill="#1AAB40"/>
        <text x="844" y="115" font-family="Segoe UI, system-ui, sans-serif" font-size="9" fill="#252423">Lakehouse · sales.sales</text>
        <text x="830" y="136" font-family="Segoe UI, system-ui, sans-serif" font-size="8" fill="#605E5C">Delta version 14 · 3,641 rows · 18m ago</text>
        <text x="830" y="152" font-family="Segoe UI, system-ui, sans-serif" font-size="8" fill="#605E5C">Read by graphcraft-core from the same workspace</text>`)}
    `;

    const lineChart = reportCard(24, 184, 760, 200, 'Revenue by month', `
      ${[0, 1, 2, 3].map((i) => `<line x1="52" y1="${344 - i * 36}" x2="744" y2="${344 - i * 36}" stroke="#F0EFEE"/>`).join('')}
      ${[0, 300, 600, 900, 1200].map((v, i) => `<text x="46" y="${344 - (v / maxRev) * 108 + 3}" text-anchor="end" font-family="Segoe UI, system-ui, sans-serif" font-size="7" fill="#8A8886">${v === 0 ? '0' : '$' + v + 'K'}</text>`).join('')}
      ${months.map((m, i) => `<text x="${lineX(i)}" y="360" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="7" fill="#605E5C">${m}</text>`).join('')}
      ${line(rev2023, '#A19F9D', 1.7, '4 3')}
      ${line(rev2024, '#118DFF', 2.2)}
      ${circles(rev2024, '#118DFF')}
      <circle cx="604" cy="198" r="3.5" fill="#118DFF"/><text x="614" y="201" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#605E5C">2024</text>
      <line x1="700" y1="198" x2="722" y2="198" stroke="#A19F9D" stroke-width="1.7" stroke-dasharray="4 3"/><text x="728" y="201" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#605E5C">2023</text>
    `);

    const columnChart = reportCard(796, 184, 360, 200, 'Revenue by continent', `${bars}
      <text x="1010" y="373" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#8A8886">Total sales · current model</text>`, '');

    const barChart = reportCard(24, 396, 430, 344, 'Top subcategories', `<text x="40" y="444" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#8A8886">Product subcategory · Total sales</text>${subcatBars}`);

    const donutCard = reportCard(466, 396, 342, 344, 'Mix by category', `<text x="628" y="510" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="16" font-weight="600" fill="#252423">$8.42M</text>
      <text x="628" y="524" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#8A8886">Total sales</text>
      ${donutPaths}
      <rect x="590" y="672" width="8" height="8" rx="1" fill="${PBI[0]}"/> <text x="603" y="680" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#605E5C">Hardware</text>
      <rect x="670" y="672" width="8" height="8" rx="1" fill="${PBI[2]}"/> <text x="683" y="680" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#605E5C">Software</text>
      <rect x="750" y="672" width="8" height="8" rx="1" fill="${PBI[3]}"/> <text x="763" y="680" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#605E5C">Services</text>`);

    const tableCard = reportCard(820, 396, 336, 344, 'Country detail', `<text x="836" y="444" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#8A8886">Territory · sorted by sales</text>
      <text x="836" y="478" font-family="Segoe UI, system-ui, sans-serif" font-size="7" font-weight="600" fill="#605E5C">COUNTRY</text>
      <text x="1010" y="478" text-anchor="end" font-family="Segoe UI, system-ui, sans-serif" font-size="7" font-weight="600" fill="#605E5C">SALES</text>
      <text x="1062" y="478" text-anchor="end" font-family="Segoe UI, system-ui, sans-serif" font-size="7" font-weight="600" fill="#605E5C">MARGIN</text>
      <text x="1126" y="478" text-anchor="end" font-family="Segoe UI, system-ui, sans-serif" font-size="7" font-weight="600" fill="#605E5C">ORDERS</text>
      ${countryRows}`);

    return pbiFrame('Sales overview', 'Sales overview · page 1 of 2', kpis + lineChart + columnChart + barChart + donutCard + tableCard);
  }

  function mockDeepDiveSvg() {
    const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
    const sales = [480, 512, 566, 604, 649, 701, 738, 782, 829, 878, 936, 998];
    const margins = [40.1, 40.6, 41.2, 41.0, 41.8, 42.4, 42.1, 42.8, 43.0, 43.4, 43.8, 44.2];
    const x = (i) => 252 + i * (440 / 11);
    const ySale = (v) => 386 - (v / 1100) * 108;
    const yMargin = (v) => 386 - ((v - 30) / 20) * 108;
    const comboBars = sales.map((v, i) => `<rect x="${x(i) - 10}" y="${ySale(v)}" width="20" height="${386 - ySale(v)}" rx="1.5" fill="#118DFF" opacity="0.85"/>`).join('');
    const marginLine = margins.map((v, i) => `${x(i).toFixed(1)},${yMargin(v).toFixed(1)}`).join(' ');

    const years = ['2023', '2024'];
    const conts = ['North America', 'Europe', 'Asia Pacific', 'Latin America'];
    const matrixVals = [
      [1420000, 1769000], [1290000, 1551000], [620000, 798000], [302000, 391000],
    ];
    const maxMatrix = 1800000;
    const matrix = conts.map((c, r) => `<text x="48" y="${542 + r * 38}" font-family="Segoe UI, system-ui, sans-serif" font-size="8.5" fill="#252423">${c}</text>` + years.map((yr, col) => {
      const v = matrixVals[r][col];
      const alpha = 0.15 + (v / maxMatrix) * 0.75;
      return `<rect x="${240 + col * 190}" y="${522 + r * 38}" width="180" height="30" rx="2" fill="#118DFF" opacity="${alpha.toFixed(2)}"/>
        <text x="${330 + col * 190}" y="${541 + r * 38}" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="8" fill="${alpha > .5 ? '#fff' : '#252423'}">$${(v / 1000).toFixed(0)}K</text>`;
    }).join('')).join('');

    const tree = [
      ['Nimbus', 54, 392, 336, '#118DFF'], ['Aurora', 138, 392, 182, '#12239E'],
      ['Kestrel', 330, 392, 150, '#E66C37'], ['Meridian', 138, 584, 190, '#6B007B'],
      ['Support Plan', 338, 584, 142, '#744EC2'],
    ];
    const treeRects = tree.map(([name, tx, ty, tw, color]) => `<rect x="${680 + tx}" y="${ty}" width="${tw}" height="${760 - ty - 22}" rx="3" fill="${color}" opacity="0.9"/>
      <text x="${680 + tx + 10}" y="${ty + 18}" font-family="Segoe UI, system-ui, sans-serif" font-size="9" font-weight="600" fill="#fff">${name}</text>`).join('');

    const slicer = reportCard(24, 68, 170, 360, 'Continent', `
      ${['North America', 'Europe', 'Asia Pacific', 'Latin America'].map((c, i) => `<rect x="40" y="${112 + i * 34}" width="11" height="11" rx="2" fill="${i < 3 ? '#118DFF' : '#FFFFFF'}" stroke="#118DFF"/>
        <text x="60" y="${122 + i * 34}" font-family="Segoe UI, system-ui, sans-serif" font-size="9" fill="#252423">${c}</text>`).join('')}
      <line x1="40" y1="286" x2="170" y2="286" stroke="#E1DFDD"/>
      <text x="40" y="308" font-family="Segoe UI, system-ui, sans-serif" font-size="8" fill="#8A8886">Selected: 3 of 4</text>`);

    const multi = reportCard(210, 68, 520, 132, 'Headline', `
      <text x="226" y="106" font-family="Segoe UI, system-ui, sans-serif" font-size="9" fill="#605E5C">TOTAL SALES</text>
      <text x="226" y="136" font-family="Segoe UI, system-ui, sans-serif" font-size="22" font-weight="600" fill="#252423">$7.05M</text>
      <text x="396" y="106" font-family="Segoe UI, system-ui, sans-serif" font-size="9" fill="#605E5C">MARGIN %</text>
      <text x="396" y="136" font-family="Segoe UI, system-ui, sans-serif" font-size="22" font-weight="600" fill="#252423">42.7%</text>
      <text x="580" y="106" font-family="Segoe UI, system-ui, sans-serif" font-size="9" fill="#605E5C">AVG ORDER</text>
      <text x="580" y="136" font-family="Segoe UI, system-ui, sans-serif" font-size="22" font-weight="600" fill="#252423">$1,936</text>
      <text x="226" y="166" font-family="Segoe UI, system-ui, sans-serif" font-size="8" fill="#8A8886">Filtered by slicer · graphcraft-core measures</text>`);

    const gauge = reportCard(746, 68, 190, 132, '2024 YTD vs last year', `
      <path d="M 778 168 A 63 63 0 0 1 904 168" fill="none" stroke="#E1DFDD" stroke-width="12" stroke-linecap="round"/>
      <path d="M 778 168 A 63 63 0 0 1 873 121" fill="none" stroke="#118DFF" stroke-width="12" stroke-linecap="round"/>
      <text x="841" y="156" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="18" font-weight="600" fill="#252423">+16%</text>
      <text x="841" y="172" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#8A8886">vs prior year</text>`);

    const funnel = reportCard(952, 68, 204, 132, 'Units by line', `
      ${[[176, 'Sensor Kit'], [142, 'Gateway'], [108, 'Analytics Seat'], [74, 'Drone Unit']].map(([v, name], i) => `<rect x="${1010 - v / 2}" y="${108 + i * 20}" width="${v}" height="15" rx="2" fill="${PBI[i]}" opacity="0.9"/>
        <text x="1054" y="${119 + i * 20}" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="7" fill="#fff">${name}</text>`).join('')}`);

    const combo = reportCard(210, 212, 520, 200, 'Revenue and margin % by month', `
      ${[0, 1, 2, 3].map((i) => `<line x1="252" y1="${386 - i * 36}" x2="700" y2="${386 - i * 36}" stroke="#F0EFEE"/>`).join('')}
      ${comboBars}
      <polyline points="${marginLine}" fill="none" stroke="#E66C37" stroke-width="2.2" stroke-linejoin="round"/>
      ${months.map((m, i) => `<text x="${x(i)}" y="402" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="7" fill="#605E5C">${m}</text>`).join('')}
      <rect x="560" y="226" width="8" height="8" rx="1" fill="#118DFF"/><text x="574" y="234" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#605E5C">Total sales</text>
      <rect x="646" y="226" width="8" height="8" rx="1" fill="#E66C37"/><text x="660" y="234" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#605E5C">Margin %</text>`);

    const waterfall = reportCard(746, 212, 410, 200, 'Margin contribution by brand', `
      ${[['Aurora', 60, 160], ['Meridian', 120, 210], ['Kestrel', 330, 140], ['Nimbus', 470, 190]].map(([name, wx, h], i) => {
        const x0 = 790 + wx;
        return `<rect x="${x0}" y="${350 - h}" width="58" height="${h}" rx="2" fill="${PBI[(i + 1) % PBI.length]}"/>
          <text x="${x0 + 29}" y="${344 - h}" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="8" font-weight="600" fill="#252423">$${Math.round(h * 9.4)}K</text>
          <text x="${x0 + 29}" y="366" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#605E5C">${name}</text>`;
      }).join('')}
      <line x1="778" y1="350" x2="1136" y2="350" stroke="#E1DFDD"/>`);

    const matrixCard = reportCard(24, 436, 620, 320, 'Revenue by continent and year', `<text x="48" y="500" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#8A8886">Territory.Continent × Calendar.Year · Total sales</text>
      <text x="330" y="500" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="8" font-weight="600" fill="#605E5C">2023</text>
      <text x="520" y="500" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="8" font-weight="600" fill="#605E5C">2024</text>
      ${matrix}`);

    const treemap = reportCard(660, 436, 496, 320, 'Revenue by product', `<text x="676" y="500" font-family="Segoe UI, system-ui, sans-serif" font-size="7.5" fill="#8A8886">Product · Total sales</text>${treeRects}`);

    return pbiFrame('Deep dive', 'Deep dive · page 2 of 2', slicer + multi + gauge + funnel + combo + waterfall + matrixCard + treemap);
  }

  function mockVisualSvg(visual) {
    const title = xmlEscape(visual && visual.title ? visual.title : 'Visual');
    const kind = xmlEscape(visual && visual.kind ? visual.kind : 'chart');
    const bars = [54, 78, 44, 92, 66, 84, 38];
    return `<svg xmlns="http://www.w3.org/2000/svg" width="640" height="400" viewBox="0 0 640 400">
      <rect width="640" height="400" fill="#FFFFFF"/>
      <text x="24" y="34" font-family="Segoe UI, system-ui, sans-serif" font-size="15" font-weight="600" fill="#252423">${title}</text>
      <text x="24" y="52" font-family="Segoe UI, system-ui, sans-serif" font-size="9" fill="#605E5C">${kind} · graphcraft-core visual</text>
      <line x1="24" y1="64" x2="616" y2="64" stroke="#E1DFDD"/>
      ${bars.map((h, i) => `<rect x="${70 + i * 68}" y="${330 - h * 1.6}" width="44" height="${h * 1.6}" rx="2" fill="${PBI[i]}" opacity="0.9"/>
        <text x="${92 + i * 68}" y="348" text-anchor="middle" font-family="Segoe UI, system-ui, sans-serif" font-size="9" fill="#605E5C">${['A', 'B', 'C', 'D', 'E', 'F', 'G'][i]}</text>`).join('')}
      <line x1="54" y1="330" x2="600" y2="330" stroke="#E1DFDD"/>
      <text x="24" y="378" font-family="Segoe UI, system-ui, sans-serif" font-size="8" fill="#8A8886">Rendered from the live graphcraft-core model · no cloud</text>
    </svg>`;
  }

  /* ======================================================================
     Section 7 — app state and shell
     ====================================================================== */

  const app = {
    state: null,
    view: 'home',
    params: {},
    epoch: 0,
    viewCleanup: null,
    agentOpen: false,
    me: null,
    providers: [],
    authError: '',
    platform: {
      plugins: null,
      pluginsError: null,
      members: null,
      membersError: null,
      jobs: null,
      jobsError: null,
      audit: null,
      auditError: null,
      lineage: null,
      lineageError: null,
    },
    chat: {
      messages: [],
      running: false,
      jobId: null,
      cursor: 0,
      timer: null,
      generation: 0,
      mounts: [],
      lastError: '',
    },
    ui: {
      lake: {
        db: null,
        table: null,
        sql: '',
        lastSqlTable: '',
        result: null,
        error: null,
        preview: null,
        previewLoading: false,
        treeFilter: '',
        collapsed: {},
      },
      pipes: {
        id: null,
        node: null,
        tab: 'config',
        rawText: '',
        run: null,
        list: [],
        pipeline: null,
        draft: null,
        busy: false,
        planBusy: false,
        runBusy: false,
      },
      streams: {
        name: null,
        list: [],
        status: null,
        events: [],
        seq: 0,
        paused: false,
        timer: null,
        newSeqs: new Set(),
      },
      reports: {
        page: 0,
        loaded: false,
        report: null,
        loading: false,
        error: null,
      },
      agent: {
        config: null,
        selected: null,
        saving: false,
        testing: false,
        testResult: null,
        error: null,
      },
      auditFilter: '',
    },
  };

  function normalizeState(raw) {
    const source = raw || {};
    const lake = source.lake || {};
    const tables = tableIndex(source);
    const databases = Array.isArray(lake.databases) && lake.databases.length
      ? lake.databases.slice()
      : Array.from(new Set(tables.map((t) => t.database))).sort();
    const streams = (source.streams || []).map(normalizeStream).filter(Boolean);
    const pipelines = (source.pipelines || []).map((p) => ({
      id: String(p.id || ''),
      name: p.name || 'Untitled pipeline',
      description: p.description || '',
      node_count: Number(p.node_count != null ? p.node_count : p.nodeCount) || 0,
      updated_at: p.updated_at || p.updatedAt || 0,
      last_run: p.last_run || p.lastRun || null,
    }));
    return {
      root: source.root || '~/graphcraft-workspace',
      lake: { databases, tables },
      streams,
      pipelines,
      report: source.report || {},
      agent: source.agent || { active: null, providers: [] },
    };
  }

  function tableFor(db, name) {
    if (!app.state) return null;
    return app.state.lake.tables.find((t) => t.database === db && t.name === name) || null;
  }

  function tablesInDb(db) {
    if (!app.state) return [];
    return app.state.lake.tables.filter((t) => t.database === db);
  }

  function providerSummary() {
    const cfg = app.ui.agent.config;
    if (cfg && cfg.providers && cfg.providers.length) {
      const active = cfg.providers.find((p) => p.id === cfg.active_provider) || cfg.providers[0];
      if (active) return { label: active.label, model: active.model, id: active.id };
    }
    if (app.state && app.state.agent) {
      const providers = app.state.agent.providers || [];
      const provider = providers.find((p) => p.id === app.state.agent.active) || providers[0];
      if (provider) return { label: provider.label, model: provider.model, id: provider.id };
    }
    return null;
  }

  function updateStatusMode(isMock) {
    const node = $('#status-mode');
    if (node) node.hidden = !isMock;
  }

  function updateChrome() {
    const title = NAV_TITLES[app.view] || 'Home';
    const crumb = $('#crumb-current');
    if (crumb) crumb.textContent = title;
    document.title = 'GraphCraft Studio · ' + title;

    $$('.nav-item').forEach((item) => {
      const active = item.dataset.view === app.view;
      item.classList.toggle('active', active);
      if (active) item.setAttribute('aria-current', 'page');
      else item.removeAttribute('aria-current');
    });
    const tables = app.state ? app.state.lake.tables.length : 0;
    const streams = app.state ? app.state.streams.length : 0;
    const pipelines = app.state ? app.state.pipelines.length : 0;
    const pages = app.state && app.state.report && app.state.report.pages;
    const pageCount = Array.isArray(pages) ? pages.length : (Number(pages) || 0);
    setNavCount('tables', tables);
    setNavCount('streams', streams);
    setNavCount('pipelines', pipelines);
    setNavCount('pages', pageCount);
    const pluginCount = app.platform.plugins ? app.platform.plugins.length : 0;
    const openJobs = app.platform.jobs
      ? app.platform.jobs.filter((job) => job.status === 'queued' || job.status === 'running').length
      : 0;
    setNavCount('plugins', pluginCount);
    setNavCount('jobs', openJobs);
    updateSessionChrome();

    const root = app.state ? app.state.root : '—';
    const statusRoot = $('#status-root');
    const railRoot = $('#rail-root');
    if (statusRoot) { statusRoot.textContent = root; statusRoot.title = root; }
    if (railRoot) { railRoot.textContent = root; railRoot.title = root; }
    const railName = $('.workspace-name');
    if (railName && app.me && activeWorkspace()) railName.textContent = activeWorkspace().name;
    const railAvatar = $('.workspace-avatar');
    if (railAvatar && app.me && activeWorkspace()) railAvatar.textContent = initials(activeWorkspace().name);

    const provider = providerSummary();
    const modelText = provider ? provider.label + ' · ' + provider.model : 'No provider';
    const modelNode = $('#status-model');
    if (modelNode) { modelNode.textContent = modelText; modelNode.title = modelText; }
    const agentLabel = $('#agent-provider-label');
    if (agentLabel) agentLabel.textContent = provider ? provider.label + ' · ' + provider.model : 'Local tools · no provider';
    const chatProvider = $('#agent-chat-provider');
    if (chatProvider) chatProvider.textContent = provider ? provider.label + ' · ' + provider.model : 'no provider';

    updateStatusMode(API.mode === 'mock');
  }

  function initials(name) {
    const parts = String(name || '').trim().split(/[\s._-]+/).filter(Boolean);
    if (!parts.length) return 'GC';
    if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase();
    return (parts[0][0] + parts[parts.length - 1][0]).toUpperCase();
  }

  function updateSessionChrome() {
    const cluster = $('#session-cluster');
    if (!cluster) return;
    cluster.hidden = !app.me;
    if (!app.me) return;
    const ws = activeWorkspace() || { id: 'local', name: 'Local workspace', role: 'admin' };
    const wsName = $('#ws-name');
    const wsRole = $('#ws-role');
    const wsMark = $('#ws-mark');
    if (wsName) { wsName.textContent = ws.name; wsName.title = ws.name + ' · workspace ' + ws.id; }
    if (wsRole) { wsRole.textContent = roleLabel(ws.role); wsRole.title = 'Your role in this workspace'; }
    if (wsMark) wsMark.textContent = initials(ws.name);

    const user = app.me.user || {};
    const local = app.me.auth.mode === 'local';
    const display = local ? 'Local operator' : (user.name || user.email || 'Signed in');
    const avatar = $('#user-avatar');
    const name = $('#user-name');
    const sub = $('#user-sub');
    if (avatar) avatar.textContent = initials(display);
    if (name) { name.textContent = display; name.title = user.email || display; }
    if (sub) {
      sub.textContent = local ? 'local mode' : roleLabel(ws.role);
      sub.title = local ? 'Local mode authenticates every request as the local operator' : (user.email || '');
    }

    const showAdmin = isAdmin();
    $$('[data-admin-only]').forEach((node) => { node.hidden = !showAdmin; });
    $$('[data-admin-group]').forEach((node) => { node.hidden = !showAdmin; });
    const trigger = $('#agent-trigger');
    if (trigger) {
      trigger.title = canUseAgent() ? 'Open the agent panel' : 'The agent is disabled for the viewer role';
      trigger.setAttribute('aria-disabled', canUseAgent() ? 'false' : 'true');
    }
    const blocked = !canUseAgent();
    $$('.chat-input').forEach((input) => {
      if (!input.dataset.placeholder) input.dataset.placeholder = input.placeholder;
      input.disabled = blocked;
      input.placeholder = blocked ? 'The agent is disabled for the viewer role' : input.dataset.placeholder;
    });
    $$('.chat-send').forEach((button) => { button.disabled = app.chat.running || blocked; });
  }

  function setNavCount(kind, value) {
    $$('[data-count="' + kind + '"]').forEach((node) => {
      node.textContent = value > 999 ? '999+' : (value || '');
    });
  }

  function toast(message, kind, title) {
    const root = $('#toast-root');
    if (!root) return;
    const variant = kind || 'success';
    const iconName = variant === 'error' ? 'alert' : variant === 'info' ? 'bell' : 'check-circle';
    const item = el('div', { className: 'toast toast-' + variant, role: 'status' },
      icon(iconName),
      el('div', { className: 'toast-copy' },
        title ? el('div', { className: 'toast-title', text: title }) : null,
        el('div', { text: String(message || '') })
      ),
      el('button', {
        className: 'icon-btn toast-close', type: 'button', 'aria-label': 'Dismiss notification',
        onClick: () => { item.classList.add('leaving'); setTimeout(() => item.remove(), 200); },
      }, icon('close'))
    );
    root.appendChild(item);
    while (root.children.length > 3) root.firstElementChild.remove();
    setTimeout(() => {
      if (!item.isConnected) return;
      item.classList.add('leaving');
      setTimeout(() => item.remove(), 200);
    }, variant === 'error' ? 6500 : 4500);
  }

  function showDialog(options) {
    const opts = options || {};
    const dialog = el('dialog', { className: 'dialog' + (opts.wide ? ' dialog-wide' : ''), 'aria-labelledby': 'dialog-title-' + uid('d') });
    const titleId = dialog.getAttribute('aria-labelledby');
    const body = el('div', { className: 'dialog-body' }, opts.body || null);
    const footer = el('div', { className: 'dialog-foot' });
    const close = () => { if (dialog.open) dialog.close(); };
    const head = el('div', { className: 'dialog-head' },
      el('div', {},
        el('div', { className: 'dialog-title', id: titleId, text: opts.title || 'Dialog' }),
        opts.subtitle ? el('div', { className: 'dialog-sub', text: opts.subtitle }) : null
      ),
      el('button', { className: 'icon-btn', type: 'button', 'aria-label': 'Close dialog', onClick: close }, icon('close'))
    );
    if (opts.note) footer.appendChild(el('span', { className: 'dialog-note', text: opts.note }));
    for (const action of opts.actions || []) {
      footer.appendChild(el('button', {
        className: 'btn ' + (action.className || ''),
        type: 'button',
        text: action.label,
        disabled: !!action.disabled,
        onClick: action.onClick,
      }));
    }
    dialog.append(head, body);
    if (footer.childNodes.length) dialog.appendChild(footer);
    $('#dialog-root').appendChild(dialog);
    dialog.addEventListener('cancel', (event) => {
      event.preventDefault();
      close();
    });
    dialog.addEventListener('close', () => {
      dialog.remove();
      if (typeof opts.onClose === 'function') opts.onClose();
    });
    dialog.showModal();
    return { dialog, close, body, footer };
  }

  function confirmAction(options) {
    const opts = options || {};
    return new Promise((resolve) => {
      let answered = false;
      const finish = (value) => {
        if (answered) return;
        answered = true;
        dialog.close();
        resolve(value);
      };
      const dialog = showDialog({
        title: opts.title || 'Are you sure?',
        subtitle: opts.message || '',
        body: opts.detail ? el('div', { className: 'field-hint', text: opts.detail }) : null,
        actions: [
          { label: 'Cancel', className: 'btn-ghost', onClick: () => finish(false) },
          { label: opts.confirmLabel || 'Confirm', className: opts.danger === false ? 'btn-primary' : 'btn-danger', onClick: () => finish(true) },
        ],
        onClose: () => { if (!answered) { answered = true; resolve(false); } },
      });
      dialog.dialog.addEventListener('click', (event) => {
        if (event.target === dialog.dialog) {
          const rect = dialog.dialog.getBoundingClientRect();
          if (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom) finish(false);
        }
      });
    });
  }

  function setAgentOpen(open, focus) {
    app.agentOpen = !!open;
    const shell = $('#app');
    if (shell) shell.classList.toggle('agent-open', app.agentOpen);
    try { localStorage.setItem('gc.agentOpen', app.agentOpen ? '1' : '0'); } catch { /* storage may be unavailable */ }
    const trigger = $('#agent-trigger');
    if (trigger) trigger.setAttribute('aria-expanded', app.agentOpen ? 'true' : 'false');
    if (app.agentOpen) {
      renderAllChats();
      if (focus !== false) {
        requestAnimationFrame(() => {
          const input = $('#agent-panel .chat-input');
          if (input) input.focus();
        });
      }
    }
  }

  function initShell() {
    const isMac = /Mac|iPhone|iPad|iPod/i.test((navigator.platform || '') + ' ' + (navigator.userAgent || ''));
    $$('#agent-trigger kbd').forEach((node) => { node.textContent = isMac ? '⌘K' : 'Ctrl K'; });
    try {
      const saved = localStorage.getItem('gc.agentOpen');
      const wide = window.matchMedia('(min-width: 1281px)').matches;
      setAgentOpen(saved == null ? wide : saved === '1', false);
    } catch {
      setAgentOpen(window.matchMedia('(min-width: 1281px)').matches, false);
    }

    const trigger = $('#agent-trigger');
    if (trigger) trigger.addEventListener('click', () => setAgentOpen(!app.agentOpen));
    const close = $('#agent-close');
    if (close) close.addEventListener('click', () => { setAgentOpen(false); if (trigger) trigger.focus(); });
    const fab = $('#agent-fab');
    if (fab) fab.addEventListener('click', () => setAgentOpen(true, true));

    const backdrop = el('div', { className: 'agent-backdrop', id: 'agent-backdrop', onClick: () => setAgentOpen(false) });
    $('#app').appendChild(backdrop);

    const railToggle = $('#rail-toggle');
    if (railToggle) railToggle.addEventListener('click', () => $('#app').classList.toggle('rail-open'));
    $$('.nav-item').forEach((item) => item.addEventListener('click', () => $('#app').classList.remove('rail-open')));

    const topRefresh = $('#top-refresh');
    if (topRefresh) topRefresh.addEventListener('click', () => refreshWorkspace(true));

    const workspace = $('#workspace-card');
    if (workspace) workspace.addEventListener('click', showWorkspaceDialog);

    const workspaceSwitch = $('#workspace-switch');
    if (workspaceSwitch) workspaceSwitch.addEventListener('click', () => openWorkspaceMenu(workspaceSwitch));
    const userChip = $('#user-chip');
    if (userChip) userChip.addEventListener('click', () => openUserMenu(userChip));

    document.addEventListener('keydown', (event) => {
      const key = event.key.toLowerCase();
      if ((event.metaKey || event.ctrlKey) && key === 'k') {
        if ($('dialog[open]')) return;
        event.preventDefault();
        setAgentOpen(!app.agentOpen, true);
        return;
      }
      if (event.key === 'Escape') {
        if ($('dialog[open]')) return;
        if (document.querySelector('.menu, .add-menu')) return;
        if (app.agentOpen) {
          setAgentOpen(false);
          if (trigger) trigger.focus();
        } else if ($('#app').classList.contains('rail-open')) {
          $('#app').classList.remove('rail-open');
        }
      }
    });

    mountChat($('#agent-panel-body'), { variant: 'panel', prompts: 4, compact: true });
  }

  function showWorkspaceDialog() {
    const provider = providerSummary();
    const state = app.state || { lake: { tables: [], databases: [] }, streams: [], pipelines: [] };
    const body = el('div', { className: 'form-stack' },
      el('div', { className: 'form-grid' },
        el('div', { className: 'field' },
          el('div', { className: 'field-label', text: 'Workspace root' }),
          el('div', { className: 'input mono', style: { display: 'flex', alignItems: 'center' }, text: state.root || '—' })
        ),
        el('div', { className: 'field' },
          el('div', { className: 'field-label', text: 'Server' }),
          el('div', { className: 'input', style: { display: 'flex', alignItems: 'center' }, text: API.mode === 'mock' ? 'Mock data (offline review)' : '127.0.0.1:8790' })
        )
      ),
      sectionHead('Contents', ''),
      el('div', { className: 'schema-strip' },
        el('span', { className: 'chip chip-accent' }, icon('database'), state.lake.databases.length + ' databases'),
        el('span', { className: 'chip' }, icon('table'), state.lake.tables.length + ' tables'),
        el('span', { className: 'chip' }, icon('pipeline'), state.pipelines.length + ' pipelines'),
        el('span', { className: 'chip' }, icon('stream'), state.streams.length + ' streams')
      ),
      el('div', { className: 'privacy-note' },
        icon('shield'),
        el('div', {},
          el('strong', { text: 'Everything stays on this machine. ' }),
          'Delta logs, stream WALs, pipeline JSON, report files and keys live under the workspace root. There is no telemetry and no cloud account.'
        )
      )
    );
    showDialog({
      title: activeWorkspace() ? activeWorkspace().name : 'Local workspace',
      subtitle: provider ? 'Active provider: ' + provider.label + ' · ' + provider.model : 'No model provider configured',
      body,
      actions: [{ label: 'Close', className: 'btn-primary', onClick: () => { const open = $('dialog[open]'); if (open) open.close(); } }],
    });
  }

  async function refreshWorkspace(manual) {
    try {
      const raw = await api('GET', '/api/state');
      app.state = normalizeState(raw);
      updateChrome();
      if (manual) toast('Workspace state refreshed', 'success', 'Up to date');
      return app.state;
    } catch (error) {
      toast(error.message || String(error), 'error', 'Could not refresh');
      if (manual) throw error;
      return app.state;
    }
  }

  /* --- hash router ------------------------------------------------------- */

  function parseHash() {
    const raw = location.hash || '#/home';
    const body = raw.replace(/^#\/?/, '');
    const queryIndex = body.indexOf('?');
    const view = (queryIndex >= 0 ? body.slice(0, queryIndex) : body) || 'home';
    const query = queryIndex >= 0 ? body.slice(queryIndex + 1) : '';
    const params = {};
    new URLSearchParams(query).forEach((value, key) => { params[key] = value; });
    return { view: NAV_TITLES[view] ? view : 'home', params };
  }

  function syncParams(params) {
    app.params = Object.assign({}, params);
    const qs = new URLSearchParams();
    for (const [key, value] of Object.entries(app.params)) {
      if (value != null && value !== '') qs.set(key, String(value));
    }
    const hash = '#/' + app.view + (qs.toString() ? '?' + qs.toString() : '');
    try { history.replaceState(null, '', hash); } catch { location.hash = hash; }
  }

  function route() {
    if (loginVisible()) return;
    const parsed = parseHash();
    app.view = parsed.view;
    app.params = parsed.params;
    app.epoch++;
    const shell = $('#app');
    if (shell) shell.classList.remove('has-inspector');
    if (typeof app.viewCleanup === 'function') {
      try { app.viewCleanup(); } catch { /* ignore */ }
      app.viewCleanup = null;
    }
    updateChrome();
    const main = $('#main');
    if (!main) return;
    clear(main);
    main.scrollTop = 0;
    const renderer = {
      home: renderHomeView,
      lakehouse: renderLakehouseView,
      pipelines: renderPipelinesView,
      streams: renderStreamsView,
      reports: renderReportsView,
      agent: renderAgentView,
      plugins: renderPluginsView,
      members: renderMembersView,
      jobs: renderJobsView,
      audit: renderAuditView,
    }[app.view] || renderHomeView;
    renderer(main);
  }

  function reloadCurrentView() {
    route();
  }

  /* ======================================================================
     Section 8 — shared UI builders
     ====================================================================== */

  function kindBadge(kind) {
    const meta = KIND_META[kind] || { label: kind || 'node', icon: 'pipeline' };
    return el('span', { className: 'kind-badge', dataset: { kind: kind || 'source' } },
      icon(meta.icon), meta.label);
  }

  function statusDot(status) {
    const normalized = String(status || '').toLowerCase();
    const cls = normalized === 'ok' || normalized === 'success' ? 'ok'
      : normalized === 'error' || normalized === 'failed' ? 'error'
        : normalized === 'running' ? 'pending' : '';
    return el('span', { className: 'status-dot ' + cls, title: normalized || 'not run' });
  }

  function panelTitle(iconName, text, right) {
    return el('div', { className: 'panel-head' },
      el('div', { className: 'panel-title' }, iconName ? icon(iconName) : null, el('span', { text })),
      right || null
    );
  }

  function normalizedCells(columns, rows, opts) {
    const options = opts || {};
    const wrap = el('div', { className: 'grid-wrap', style: options.maxHeight ? { maxHeight: options.maxHeight + 'px' } : null });
    if (!columns.length) {
      wrap.appendChild(el('div', { className: 'grid-empty', text: options.emptyText || 'No columns' }));
      return wrap;
    }
    const table = el('table', { className: 'grid' });
    const thead = el('thead');
    const headRow = el('tr');
    if (options.rowNumbers) headRow.appendChild(el('th', { className: 'row-num', scope: 'col', text: '#' }));
    for (const col of columns) {
      headRow.appendChild(el('th', { scope: 'col' },
        el('span', { text: col.name }),
        el('span', { className: 'col-type', text: col.data_type || '' })
      ));
    }
    thead.appendChild(headRow);
    const tbody = el('tbody');
    if (!rows.length) {
      const td = el('td', { colspan: columns.length + (options.rowNumbers ? 1 : 0) }, el('div', { className: 'grid-empty', text: options.emptyText || 'No rows' }));
      tbody.appendChild(el('tr', {}, td));
    } else {
      rows.forEach((row, rowIndex) => {
        const tr = el('tr');
        if (options.rowNumbers) tr.appendChild(el('td', { className: 'row-num', text: String(rowIndex + 1) }));
        columns.forEach((col, index) => {
          const value = row[index];
          let cls = '';
          let display;
          if (value == null) { cls = 'cell-null'; display = 'null'; }
          else if (typeof value === 'boolean') { cls = 'cell-bool'; display = value ? 'true' : 'false'; }
          else if (typeof value === 'number') {
            cls = 'cell-num';
            display = isNumericType(col.data_type) && /(_id|key)$/i.test(col.name) ? String(value) : fmtDecimal(value);
          } else if (typeof value === 'object') { cls = 'cell-mono'; display = jsonPreview(value, 200); }
          else { display = String(value); if (isNumericType(col.data_type)) cls = 'cell-num'; }
          tr.appendChild(el('td', { className: cls, title: display }, display));
        });
        tbody.appendChild(tr);
      });
    }
    table.append(thead, tbody);
    wrap.appendChild(table);
    return wrap;
  }

  function renderGridInto(host, columns, rows, opts) {
    clear(host);
    host.appendChild(normalizedCells(columns, rows, opts));
  }

  function schemaStrip(schema) {
    const cols = schemaColumns(schema);
    if (!cols.length) return el('span', { className: 'field-hint', text: 'No columns reported.' });
    const strip = el('div', { className: 'schema-strip' });
    for (const col of cols) {
      strip.appendChild(el('span', { className: 'schema-chip' },
        el('span', { className: 'col-name', text: col.name }),
        el('span', { className: 'col-type', text: typeLabel(col.data_type) }),
        el('span', { className: 'nullable-dot', title: col.nullable ? 'Nullable' : 'Not null' })
      ));
    }
    return strip;
  }

  function tabset(items, active, onSelect, extraClass) {
    const wrap = el('div', { className: 'tabset ' + (extraClass || ''), role: 'tablist' });
    items.forEach((item) => {
      const button = el('button', {
        className: 'tab' + (item.key === active ? ' active' : ''),
        type: 'button',
        role: 'tab',
        'aria-selected': item.key === active ? 'true' : 'false',
        tabindex: item.key === active ? '0' : '-1',
        onClick: () => onSelect(item.key),
      }, item.label, item.count != null ? el('span', { className: 'count', text: String(item.count) }) : null);
      wrap.appendChild(button);
    });
    wrap.addEventListener('keydown', (event) => {
      if (!['ArrowRight', 'ArrowLeft', 'Home', 'End'].includes(event.key)) return;
      const tabs = $$('[role="tab"]', wrap);
      const current = tabs.indexOf(document.activeElement);
      if (current < 0) return;
      event.preventDefault();
      let next = current;
      if (event.key === 'ArrowRight') next = (current + 1) % tabs.length;
      if (event.key === 'ArrowLeft') next = (current - 1 + tabs.length) % tabs.length;
      if (event.key === 'Home') next = 0;
      if (event.key === 'End') next = tabs.length - 1;
      tabs.forEach((tab, i) => { tab.tabIndex = i === next ? 0 : -1; });
      tabs[next].focus();
    });
    return wrap;
  }

  function statCard(options) {
    const values = options.spark || [];
    const path = sparklinePath(values, 76, 26, 2);
    return el('div', { className: 'stat-card', style: { '--stat-color': options.color || '#4cc9f0', '--stat-bg': options.bg || 'rgba(76,201,240,.1)', '--stat-glow': options.glow || 'rgba(76,201,240,.09)' } },
      el('div', { className: 'stat-top' },
        el('span', { className: 'stat-label', text: options.label }),
        el('span', { className: 'stat-icon' }, icon(options.icon))
      ),
      el('div', { className: 'stat-value', text: options.value }),
      el('div', { className: 'stat-foot' },
        el('span', { className: 'stat-note', text: options.note || '' }),
        options.trend ? el('span', { className: 'stat-trend', text: options.trend }) : null
      ),
      values.length ? svgEl('svg', { class: 'stat-spark', viewBox: '0 0 76 26', 'aria-hidden': 'true' },
        svgEl('path', { class: 'area', d: path.area }),
        svgEl('path', { class: 'line', d: path.line })
      ) : null
    );
  }

  function fmtNodeValue(value) {
    if (value == null) return '—';
    if (typeof value === 'object') return jsonPreview(value, 80);
    return String(value);
  }

  function nodeConfigSummary(node) {
    const config = node.config || {};
    switch (node.kind) {
      case 'source':
        return config.database && config.table ? config.database + '.' + config.table : 'choose a table';
      case 'filter': return config.expr || 'no expression';
      case 'select': return (config.columns || []).length + ' columns';
      case 'derive': return (config.name || 'new_column') + ' = ' + (config.expr || '…');
      case 'aggregate': return 'by ' + ((config.group_by || []).join(', ') || '—') + ' · ' + (config.aggregations || []).length + ' aggs';
      case 'join': return 'with ' + (config.with || '—') + ' · ' + (config.how || 'inner');
      case 'dedupe': return 'keys ' + ((config.keys || []).join(', ') || '—');
      case 'sort': return (config.by || []).map((b) => b.expr + (b.desc ? ' ↓' : ' ↑')).join(', ') || 'no keys';
      case 'limit': return 'n = ' + (config.n != null ? config.n : '—');
      case 'sink': return (config.database || '?') + '.' + (config.table || '?') + ' · ' + (config.mode || 'append');
      default: return '';
    }
  }

  /* ======================================================================
     Section 9 — Home
     ====================================================================== */

  function activityFeed() {
    if (!app.state) return [];
    const items = [];
    for (const table of app.state.lake.tables) {
      if (!table.updated_at) continue;
      items.push({
        at: table.updated_at,
        icon: 'table',
        title: 'Committed ' + table.database + '.' + table.name,
        meta: 'Delta v' + table.version + ' · ' + fmtInt(table.row_count) + ' rows · ' + fmtBytes(table.size_bytes),
        accent: '#4cc9f0',
      });
    }
    for (const pipeline of app.state.pipelines) {
      items.push({
        at: pipeline.updated_at,
        icon: 'pipeline',
        title: 'Pipeline ' + pipeline.name + (pipeline.last_run ? ' ran' : ' edited'),
        meta: pipeline.node_count + ' nodes · ' + (pipeline.last_run || 'not run yet'),
        accent: '#7c5cff',
        href: '#/pipelines?p=' + encodeURIComponent(pipeline.id),
      });
    }
    for (const stream of app.state.streams) {
      items.push({
        at: stream.last_flush_at || stream.spec.created_at,
        icon: 'stream',
        title: 'Stream ' + stream.spec.name + ' · ' + fmtInt(stream.committed_events) + ' committed',
        meta: stream.pending + ' pending · target v' + stream.target_version,
        accent: '#3ddc97',
        href: '#/streams?s=' + encodeURIComponent(stream.spec.name),
      });
    }
    return items
      .filter((item) => toMs(item.at) > 0)
      .sort((a, b) => toMs(b.at) - toMs(a.at))
      .slice(0, 7);
  }

  function renderHomeView(main) {
    if (!app.state) {
      main.appendChild(el('div', { className: 'view' }, makeSkeleton(8)));
      return;
    }
    const state = app.state;
    const tables = state.lake.tables;
    const streams = state.streams;
    const pipelines = state.pipelines;
    const pages = Array.isArray(state.report.pages) ? state.report.pages.length : (Number(state.report.pages) || 0);
    const visuals = Number(state.report.visuals) || (Array.isArray(state.report.pages) ? state.report.pages.reduce((s, p) => s + (p.visuals || []).length, 0) : 0);
    const activity = activityFeed();
    const latest = activity.length ? relTime(activity[0].at) : 'no activity yet';
    const totalRows = tables.reduce((sum, t) => sum + t.row_count, 0);
    const pending = streams.reduce((sum, s) => sum + s.pending, 0);
    const healthy = pipelines.filter((p) => p.last_run === 'ok').length;

    const view = el('div', { className: 'view home-view' });
    const hero = el('div', { className: 'home-hero' },
      el('div', {},
        el('div', { className: 'eyebrow', text: 'GraphCraft Studio · local workspace' }),
        el('h1', { className: 'greeting' }, greeting() + '. ', el('em', { text: 'Your lakehouse is ready.' })),
        el('div', { className: 'home-sub', text: 'Delta tables, real-time streams, editable pipelines, SVG reports and an agent with your own model. No cloud account.' })
      ),
      el('div', { className: 'hero-meta' },
        el('span', { className: 'chip chip-green' }, el('span', { className: 'live-dot' }), 'Workspace healthy'),
        el('span', { className: 'chip' }, icon('clock'), 'Activity ' + latest)
      )
    );
    view.appendChild(hero);
    const homeReadOnly = readOnlyBanner('agent');
    if (homeReadOnly) view.appendChild(homeReadOnly);

    const stats = el('div', { className: 'stat-grid' },
      statCard({
        label: 'Tables', icon: 'table', value: fmtInt(tables.length),
        note: state.lake.databases.length + ' databases · ' + fmtCompact(totalRows) + ' rows',
        color: '#4cc9f0', bg: 'rgba(76,201,240,.1)', trend: 'Delta',
        spark: [14, 18, 16, 22, 26, 24, 29, 33, 31, 36],
      }),
      statCard({
        label: 'Streams', icon: 'stream', value: fmtInt(streams.length),
        note: pending ? pending + ' pending now' : 'all events committed',
        color: '#3ddc97', bg: 'rgba(61,220,151,.1)',
        trend: streams.length ? 'live' : 'ready',
        spark: [8, 18, 12, 24, 32, 18, 38, 26, 44, 30],
      }),
      statCard({
        label: 'Pipelines', icon: 'pipeline', value: fmtInt(pipelines.length),
        note: healthy + ' healthy · ' + pipelines.reduce((s, p) => s + p.node_count, 0) + ' nodes',
        color: '#a78bfa', bg: 'rgba(124,92,255,.12)',
        trend: pipelines.length ? 'DAGs' : 'start',
        spark: [6, 9, 7, 12, 10, 15, 14, 18, 17, 21],
      }),
      statCard({
        label: 'Report pages', icon: 'report', value: fmtInt(pages),
        note: visuals + ' visuals · graphcraft-core',
        color: '#f4b740', bg: 'rgba(244,183,64,.1)', trend: 'Power BI',
        spark: [4, 7, 6, 10, 9, 13, 12, 15, 14, 17],
      })
    );
    view.appendChild(stats);

    const composerText = el('textarea', {
      id: 'home-composer', rows: '3',
      placeholder: 'Ask Studio to build a pipeline, query the lakehouse, or change a report…',
      'aria-label': 'Ask Studio about your workspace',
      onInput: () => { composerText.style.height = 'auto'; composerText.style.height = Math.min(composerText.scrollHeight, 180) + 'px'; },
      onKeydown: (event) => {
        if ((event.metaKey || event.ctrlKey) && event.key === 'Enter') {
          event.preventDefault();
          submitHomePrompt(composerText.value);
        }
      },
    });
    const composer = el('div', { className: 'composer' },
      el('div', { className: 'composer-inner' },
        el('div', { className: 'composer-label' }, icon('agent'), 'Ask Studio'),
        composerText
      ),
      el('div', { className: 'composer-foot' },
        el('span', { className: 'composer-hint' }, 'Routes to the agent chat · ', el('kbd', { text: '⌘↵' }), ' to send'),
        el('span', { className: 'toolbar-spacer' }),
        gateButton(el('button', {
          className: 'btn btn-primary btn-lg', type: 'button',
          onClick: (event) => {
            const btn = event.currentTarget;
            btn.dataset.loading = 'true';
            setTimeout(() => { btn.dataset.loading = 'false'; }, 400);
            submitHomePrompt(composerText.value);
          },
        }, icon('agent'), 'Ask agent'), 'agent', 'use the agent')
      ),
      el('div', { className: 'suggest-row' },
        SUGGESTIONS.slice(0, 4).map((prompt) => el('button', {
          className: 'suggest-chip', type: 'button',
          onClick: () => {
            composerText.value = prompt;
            composerText.focus();
          },
        }, icon('wand'), prompt))
      )
    );

    const quick = el('div', { className: 'quick-grid' },
      quickLink('lake', 'lakehouse', 'Browse the lakehouse', tables.length + ' tables · Delta Lake', (tableFor('sales', 'sales') ? { db: 'sales', t: 'sales' } : null)),
      quickLink('pipeline', 'pipelines', 'Open a pipeline', pipelines[0] ? pipelines[0].name : 'Build your first DAG', (pipelines[0] ? { p: pipelines[0].id } : null)),
      quickLink('stream', 'streams', 'Tail a live stream', streams[0] ? streams[0].spec.name : 'Create a stream', (streams[0] ? { s: streams[0].spec.name } : null)),
      quickLink('report', 'reports', 'View the report', (state.report.name || 'Contoso Sales') + ' · ' + pages + ' pages', { page: '0' })
    );

    const activityList = el('div', { className: 'activity-list' });
    if (activity.length) {
      for (const item of activity) {
        const row = el(item.href ? 'a' : 'div', {
          className: 'activity-row',
          href: item.href || null,
          style: item.href ? { color: 'inherit' } : null,
        },
          el('span', { className: 'activity-icon', style: { color: item.accent } }, icon(item.icon)),
          el('div', { className: 'activity-main' },
            el('div', { className: 'activity-title', text: item.title }),
            el('div', { className: 'activity-meta' }, item.meta)
          ),
          el('span', { className: 'activity-time', text: relTime(item.at) })
        );
        activityList.appendChild(row);
      }
    } else {
      activityList.appendChild(emptyState('clock', 'Nothing has happened yet', 'Create a table or run a pipeline to seed the timeline.'));
    }

    const activityPanel = el('div', { className: 'panel activity-panel' },
      panelTitle('bell', 'Recent activity', el('a', { className: 'btn btn-sm btn-ghost', href: '#/lakehouse' }, 'Open workspace', icon('arrow-right'))),
      activityList
    );

    view.appendChild(el('div', { className: 'home-grid' },
      el('div', {}, composer, quick),
      activityPanel
    ));
    appendLineagePanel(view);
    main.appendChild(view);
    loadLineage(app.epoch);
  }

  function quickLink(iconName, view, title, sub, params) {
    const query = params ? '?' + new URLSearchParams(params).toString() : '';
    return el('a', { className: 'quick-link', href: '#/' + view + query },
      el('span', { className: 'q-icon' }, icon(iconName)),
      el('span', { className: 'q-copy' },
        el('span', { className: 'q-title', text: title }),
        el('span', { className: 'q-sub', text: sub })
      ),
      icon('arrow-right', 'icon-arrow')
    );
  }

  function submitHomePrompt(prompt) {
    const text = String(prompt || '').trim();
    if (!text) {
      toast('Describe what you want to build or ask.', 'info', 'Add a prompt');
      return;
    }
    if (!guardCapability('agent')) return;
    if (app.chat.running) {
      toast('The agent is still working. Wait for it to finish or stop it first.', 'info', 'Agent busy');
      return;
    }
    setAgentOpen(true, true);
    sendChat(text);
    const area = $('#home-composer');
    if (area) area.value = '';
  }

  /* ======================================================================
     Section 10 — Lakehouse
     ====================================================================== */

  function defaultSql(db, table) {
    return 'SELECT *\nFROM ' + db + '.' + table + '\nLIMIT 100;';
  }

  function storageGet(key) {
    try { return sessionStorage.getItem(key); } catch { return null; }
  }
  function storageSet(key, value) {
    try { sessionStorage.setItem(key, value); } catch { /* ignore */ }
  }

  function renderLakehouseView(main) {
    if (!app.state) { main.appendChild(el('div', { className: 'view' }, makeSkeleton(8))); return; }
    const tables = app.state.lake.tables.slice().sort((a, b) => (a.database + a.name).localeCompare(b.database + b.name));
    const databases = Array.from(new Set(tables.map((t) => t.database))).sort();
    const epoch = app.epoch;

    const view = el('div', { className: 'view view-fill' });
    const head = el('div', { className: 'view-head' },
      el('div', {},
        el('div', { className: 'view-title-row' }, el('h1', { className: 'view-title', text: 'Lakehouse' }),
          el('span', { className: 'badge badge-accent', text: 'Delta Lake' })),
        el('div', { className: 'view-sub', text: 'Browse databases, inspect schemas and query tables. Data files and _delta_log commits are the source of truth on disk.' })
      ),
      el('div', { className: 'view-actions' },
        gateButton(el('button', { className: 'btn', type: 'button', onClick: () => openNewTableDialog(epoch) }, icon('plus'), 'New table'), 'write', 'create tables'),
        el('button', { className: 'btn btn-ghost', type: 'button', onClick: () => refreshWorkspace(true).then(() => reloadCurrentView()) }, icon('refresh'), 'Refresh')
      )
    );
    view.appendChild(head);
    const lakeReadOnly = readOnlyBanner('write');
    if (lakeReadOnly) view.appendChild(lakeReadOnly);

    if (!tables.length) {
      view.appendChild(el('div', { className: 'panel', style: { flex: '1 1 auto' } },
        emptyState('lake', 'The lakehouse is empty', 'Create a Delta table with typed columns. Every table is a real Parquet + _delta_log directory you can read with DuckDB or Spark.',
          el('button', { className: 'btn btn-primary', type: 'button', onClick: () => openNewTableDialog(epoch) }, icon('plus'), 'Create your first table'))
      ));
      main.appendChild(view);
      return;
    }

    let db = app.params.db;
    let tableName = app.params.t;
    let found = db && tableName ? tableFor(db, tableName) : null;
    if (!found && app.ui.lake.db && app.ui.lake.table) {
      found = tableFor(app.ui.lake.db, app.ui.lake.table);
      if (found) { db = found.database; tableName = found.name; }
    }
    if (!found) {
      found = tables[0];
      db = found.database;
      tableName = found.name;
    }

    const selectionChanged = app.ui.lake.db !== db || app.ui.lake.table !== tableName;
    app.ui.lake.db = db;
    app.ui.lake.table = tableName;
    if (selectionChanged || !app.ui.lake.sql) {
      const savedSql = storageGet('gc.lake.sql');
      const savedTable = storageGet('gc.lake.sql.table');
      app.ui.lake.sql = (savedTable === db + '.' + tableName && savedSql) ? savedSql : defaultSql(db, tableName);
      app.ui.lake.result = null;
      app.ui.lake.error = null;
      storageSet('gc.lake.sql', app.ui.lake.sql);
      storageSet('gc.lake.sql.table', db + '.' + tableName);
    }
    syncParams({ db, t: tableName });

    const layout = el('div', { className: 'lake-layout' });
    const treePanel = el('div', { className: 'panel tree-panel' });
    const detail = el('div', { className: 'detail-pane', id: 'lake-detail' });
    layout.append(treePanel, detail);
    view.appendChild(layout);
    main.appendChild(view);

    renderLakeTree(treePanel, databases, tables, db, tableName, epoch);
    renderLakeDetail(detail, found, epoch);
  }

  function renderLakeTree(panel, databases, tables, activeDb, activeTable, epoch) {
    clear(panel);
    const filterInput = el('input', {
      className: 'input', type: 'search', placeholder: 'Filter tables…',
      'aria-label': 'Filter tables', value: app.ui.lake.treeFilter,
    });
    filterInput.addEventListener('input', debounce(() => {
      app.ui.lake.treeFilter = filterInput.value;
      renderTreeRows(scroll, databases, tables, activeDb, activeTable, epoch);
    }, 120));
    panel.appendChild(el('div', { className: 'tree-head' },
      el('div', { className: 'input-wrap' }, icon('search'), filterInput)
    ));
    const scroll = el('div', { className: 'tree-scroll' });
    panel.appendChild(scroll);
    panel.appendChild(el('div', { className: 'tree-foot' },
      el('button', { className: 'btn btn-sm btn-ghost', type: 'button', onClick: () => openNewTableDialog(epoch) }, icon('plus'), 'New table'),
      el('span', { className: 'toolbar-spacer' }),
      el('span', { className: 'field-hint', text: tables.length + ' tables' })
    ));
    renderTreeRows(scroll, databases, tables, activeDb, activeTable, epoch);
  }

  function renderTreeRows(host, databases, tables, activeDb, activeTable, epoch) {
    clear(host);
    const filter = (app.ui.lake.treeFilter || '').trim().toLowerCase();
    let any = false;
    for (const db of databases) {
      const dbTables = tables.filter((t) => t.database === db && (!filter || (t.name + ' ' + t.schema.map((c) => c.name).join(' ')).toLowerCase().includes(filter)));
      if (!dbTables.length) continue;
      any = true;
      const collapsed = !filter && !!app.ui.lake.collapsed[db];
      const group = el('div', { className: 'db-group' });
      const dbRow = el('button', {
        className: 'db-row', type: 'button', 'aria-expanded': collapsed ? 'false' : 'true',
        onClick: () => {
          app.ui.lake.collapsed[db] = !app.ui.lake.collapsed[db];
          renderTreeRows(host, databases, tables, activeDb, activeTable, epoch);
        },
      }, icon('chevron-down', 'db-chevron'), icon('database'), el('span', { className: 'db-name', text: db }), el('span', { className: 'db-count', text: String(dbTables.length) }));
      group.appendChild(dbRow);
      if (!collapsed) {
        const rows = el('div', { className: 'table-rows' });
        for (const table of dbTables) {
          const active = table.database === activeDb && table.name === activeTable;
          rows.appendChild(el('button', {
            className: 'table-row' + (active ? ' active' : ''), type: 'button',
            'aria-current': active ? 'true' : null,
            title: table.database + '.' + table.name + ' · ' + fmtInt(table.row_count) + ' rows · v' + table.version,
            onClick: () => selectLakeTable(table.database, table.name, epoch),
          }, icon('table'), el('span', { className: 't-name', text: table.name }), el('span', { className: 't-meta', text: 'v' + table.version + ' · ' + fmtCompact(table.row_count) })));
        }
        group.appendChild(rows);
      }
      host.appendChild(group);
    }
    if (!any) {
      host.appendChild(el('div', { className: 'grid-empty', text: 'No tables match "' + (filter || '') + '".' }));
    }
  }

  function selectLakeTable(db, tableName, epoch) {
    if (app.epoch !== epoch) return;
    const changed = app.ui.lake.db !== db || app.ui.lake.table !== tableName;
    app.ui.lake.db = db;
    app.ui.lake.table = tableName;
    if (changed) {
      app.ui.lake.sql = defaultSql(db, tableName);
      app.ui.lake.result = null;
      app.ui.lake.error = null;
      storageSet('gc.lake.sql', app.ui.lake.sql);
      storageSet('gc.lake.sql.table', db + '.' + tableName);
    }
    syncParams({ db, t: tableName });
    const tree = $('.tree-panel');
    if (tree && app.state) {
      const databases = Array.from(new Set(app.state.lake.tables.map((t) => t.database))).sort();
      renderTreeRows($('.tree-scroll', tree), databases, app.state.lake.tables, db, tableName, epoch);
    }
    const detail = $('#lake-detail');
    const info = tableFor(db, tableName);
    if (detail && info) renderLakeDetail(detail, info, epoch);
  }

  function renderLakeDetail(host, table, epoch) {
    clear(host);
    if (!table) {
      host.appendChild(emptyState('table', 'Select a table', 'Pick a table from the tree to inspect its schema and rows.'));
      return;
    }
    const head = el('div', { className: 'detail-head' },
      el('div', {},
        el('div', { className: 'detail-title' }, icon('table'), el('span', { className: 'db-part', text: table.database }), el('span', { className: 'path-sep', text: '/' }), el('span', { text: table.name })),
        el('div', { className: 'detail-meta' },
          el('span', { className: 'chip chip-accent chip-mono', text: 'v' + table.version }),
          el('span', { className: 'chip' }, formatIcon('rows'), fmtInt(table.row_count) + ' ' + plural(table.row_count, 'row')),
          el('span', { className: 'chip' }, formatIcon('database'), fmtBytes(table.size_bytes)),
          el('span', { className: 'chip chip-muted' }, formatIcon('clock'), relTime(table.updated_at)),
          table.last_commit ? el('span', { className: 'chip chip-mono chip-muted', title: 'Last Delta commit', text: truncate(table.last_commit, 18) }) : null
        )
      ),
      el('div', { className: 'toolbar' },
        el('button', { className: 'btn', type: 'button', onClick: () => appendSampleRow(table, epoch) }, icon('plus'), 'Append row'),
        el('button', { className: 'btn', type: 'button', onClick: (event) => copyTableCsv(table, event.currentTarget) }, icon('csv'), 'Copy CSV'),
        el('button', { className: 'btn btn-danger', type: 'button', onClick: () => deleteTable(table, epoch) }, icon('trash'), 'Delete')
      )
    );
    host.appendChild(head);

    const schemaPanel = el('div', { className: 'panel' },
      panelTitle('columns', 'Schema', el('span', { className: 'field-hint', text: table.schema.length + ' columns' })),
      el('div', { className: 'panel-body' }, schemaStrip(table.schema))
    );
    host.appendChild(schemaPanel);

    const previewBody = el('div', { className: 'panel-body', id: 'lake-preview-body' });
    const previewCount = el('span', { className: 'field-hint', id: 'lake-preview-count', text: 'Loading rows…' });
    const previewPanel = el('div', { className: 'panel preview-panel' },
      panelTitle('table', 'Data preview', el('div', { className: 'toolbar' },
        previewCount,
        el('button', { className: 'icon-btn', type: 'button', 'aria-label': 'Reload preview', title: 'Reload preview', onClick: () => loadTablePreview(table, epoch) }, icon('refresh'))
      )),
      previewBody
    );
    host.appendChild(previewPanel);

    const resultHost = el('div', { className: 'query-output', id: 'lake-query-output' });
    const resultBar = el('div', { className: 'result-bar', id: 'lake-result-bar' });
    const editor = el('textarea', {
      className: 'sql-editor', spellcheck: 'false', 'aria-label': 'SQL query editor',
      value: app.ui.lake.sql,
    });
    editor.addEventListener('input', () => {
      app.ui.lake.sql = editor.value;
      storageSet('gc.lake.sql', editor.value);
      storageSet('gc.lake.sql.table', table.database + '.' + table.name);
    });
    editor.addEventListener('keydown', (event) => {
      if ((event.metaKey || event.ctrlKey) && event.key === 'Enter') {
        event.preventDefault();
        runLakeSql(editor, resultHost, resultBar, epoch);
      }
    });
    const runButton = el('button', {
      className: 'btn btn-primary', type: 'button',
      onClick: () => runLakeSql(editor, resultHost, resultBar, epoch),
    }, icon('play'), 'Run query');
    const sqlPanel = el('div', { className: 'panel sql-panel' },
      el('div', { className: 'panel-head sql-head' },
        el('div', { className: 'panel-title' }, icon('terminal'), el('span', { text: 'SQL console' })),
        el('div', { className: 'toolbar' },
          el('span', { className: 'chip chip-mono', text: 'SELECT · WHERE · GROUP BY' }),
          el('button', {
            className: 'btn btn-sm btn-ghost', type: 'button',
            onClick: () => {
              app.ui.lake.sql = defaultSql(table.database, table.name);
              editor.value = app.ui.lake.sql;
              app.ui.lake.result = null;
              app.ui.lake.error = null;
              storageSet('gc.lake.sql', app.ui.lake.sql);
              storageSet('gc.lake.sql.table', table.database + '.' + table.name);
              renderQueryOutput(resultHost, resultBar, null, null);
            },
          }, 'Reset')
        )
      ),
      el('div', { className: 'editor-shell' }, editor),
      el('div', { className: 'editor-foot' },
        runButton,
        el('span', { className: 'field-hint', text: 'Runs against the local lake · max 500 rows' }),
        el('span', { className: 'editor-hint' }, 'Run ', el('kbd', { text: 'Ctrl/⌘ + Enter' }))
      ),
      resultBar,
      resultHost
    );
    host.appendChild(sqlPanel);

    if (app.ui.lake.result || app.ui.lake.error) renderQueryOutput(resultHost, resultBar, app.ui.lake.result, app.ui.lake.error);
    else renderQueryOutput(resultHost, resultBar, null, null);
    loadTablePreview(table, epoch);
  }

  function formatIcon(name) { return icon(name, 'icon-sm'); }

  async function loadTablePreview(table, epoch) {
    const body = $('#lake-preview-body');
    if (!body) return;
    clear(body);
    body.appendChild(makeSkeleton(4));
    const count = $('#lake-preview-count');
    if (count) count.textContent = 'Loading rows…';
    try {
      const data = await api('GET', '/api/lake/tables/' + encodeURIComponent(table.database) + '/' + encodeURIComponent(table.name) + '?limit=200');
      if (app.epoch !== epoch || !body.isConnected) return;
      if (app.ui.lake.db !== table.database || app.ui.lake.table !== table.name) return;
      const cols = schemaColumns(data.schema || table.schema);
      const rows = (data.rows || []).map((r) => Array.isArray(r) ? r : cols.map((c) => r[c.name]));
      app.ui.lake.preview = { cols, rows };
      clear(body);
      body.appendChild(normalizedCells(cols, rows, { maxHeight: 292, emptyText: 'This table has no rows yet. Append a sample row.' }));
      if (count) count.textContent = fmtInt(rows.length) + ' of ' + fmtInt(table.row_count) + ' ' + plural(table.row_count, 'row');
    } catch (error) {
      if (app.epoch !== epoch || !body.isConnected) return;
      clear(body);
      body.appendChild(el('div', { className: 'form-error' }, icon('alert'), el('span', { text: error.message || 'Could not load table data.' })));
      if (count) count.textContent = 'Preview failed';
    }
  }

  function renderQueryOutput(host, bar, result, error) {
    clear(host);
    clear(bar);
    if (error) {
      host.appendChild(el('div', { className: 'query-error' }, icon('alert'), el('div', { text: error })));
      bar.appendChild(el('span', { className: 'error', text: 'Query failed' }));
      bar.appendChild(el('span', { className: 'toolbar-spacer' }));
      bar.appendChild(el('span', { className: 'field-hint', text: 'Check table and column names, or try SHOW TABLES.' }));
      return;
    }
    if (!result) {
      host.appendChild(el('div', { className: 'grid-empty', text: 'Run a query to see results. Preview above is a direct table read.' }));
      bar.append(
        el('span', { className: 'field-hint', text: 'Ready · 500 row cap · local execution' }),
        el('span', { className: 'toolbar-spacer' }),
        el('span', { className: 'chip chip-mono', text: 'Ctrl/⌘ + Enter' })
      );
      return;
    }
    const normalized = normalizeQueryResult(result);
    host.appendChild(normalizedCells(normalized.columns, normalized.rows, { maxHeight: 330, emptyText: 'The query returned no rows.' }));
    append(bar,
      el('span', {}, el('strong', { text: fmtInt(normalized.row_count) }), ' ' + plural(normalized.row_count, 'row')),
      el('span', { className: 'field-hint', text: '· ' + fmtMs(normalized.took_ms) + ' execution' }),
      normalized.truncated ? el('span', { className: 'chip chip-amber', text: 'truncated' }) : null,
      el('span', { className: 'toolbar-spacer' }),
      el('button', {
        className: 'btn btn-sm btn-ghost', type: 'button',
        onClick: async () => {
          const ok = await copyText(toCsv(normalized.columns, normalized.rows));
          toast(ok ? 'Copied ' + fmtInt(normalized.rows.length) + ' rows as CSV.' : 'Clipboard is unavailable in this browser.', ok ? 'success' : 'error', ok ? 'Result copied' : 'Copy failed');
        },
      }, icon('copy'), 'Copy CSV')
    );
  }

  async function runLakeSql(editor, resultHost, resultBar, epoch) {
    const sql = editor.value.trim();
    if (!sql) { toast('Write a SELECT query first.', 'info', 'Nothing to run'); editor.focus(); return; }
    app.ui.lake.sql = editor.value;
    storageSet('gc.lake.sql', editor.value);
    storageSet('gc.lake.sql.table', app.ui.lake.db + '.' + app.ui.lake.table);
    const runBtn = $('.btn-primary', editor.closest('.sql-panel'));
    if (runBtn) runBtn.dataset.loading = 'true';
    clear(resultHost);
    resultHost.appendChild(el('div', { className: 'result-bar' }, el('span', { className: 'spinner' }), 'Running against the local lake…'));
    try {
      const raw = await api('POST', '/api/lake/query', { sql });
      if (app.epoch !== epoch) return;
      const result = normalizeQueryResult(raw);
      app.ui.lake.result = result;
      app.ui.lake.error = null;
      renderQueryOutput(resultHost, resultBar, result, null);
    } catch (error) {
      if (app.epoch !== epoch) return;
      app.ui.lake.result = null;
      app.ui.lake.error = error.message || String(error);
      renderQueryOutput(resultHost, resultBar, null, app.ui.lake.error);
      toast(error.message || 'Query failed', 'error', 'SQL error');
    } finally {
      if (runBtn) runBtn.dataset.loading = 'false';
    }
  }

  function sampleValueFor(col) {
    const name = String(col.name || '').toLowerCase();
    const type = typeLabel(col.data_type);
    if (type === 'long') {
      if (name.includes('key')) return 1 + Math.floor(Math.random() * 8);
      if (name.includes('quantity')) return 1 + Math.floor(Math.random() * 12);
      if (name.includes('year')) return 2024;
      if (name.includes('conversions')) return 40 + Math.floor(Math.random() * 500);
      return 1 + Math.floor(Math.random() * 900);
    }
    if (type === 'double') {
      if (name.includes('price') || name.includes('sales') || name.includes('cost') || name.includes('revenue') || name.includes('budget') || name.includes('spend')) {
        return Math.round((20 + Math.random() * 4800) * 100) / 100;
      }
      if (name.includes('margin') || name.includes('pct')) return Math.round((30 + Math.random() * 20) * 10) / 10;
      return Math.round(Math.random() * 1000 * 100) / 100;
    }
    if (type === 'boolean') return Math.random() > 0.5;
    if (type === 'date') return new Date().toISOString().slice(0, 10);
    if (type === 'timestamp') return new Date().toISOString();
    if (type === 'json') return { source: 'sample' };
    if (name.includes('order_id')) return 'SO-' + String(700000 + Math.floor(Math.random() * 99999));
    if (name.includes('campaign')) return 'CMP-' + String(2000 + Math.floor(Math.random() * 999));
    if (name.includes('region') || name.includes('country')) return ['Germany', 'United States', 'Japan', 'Brazil'][Math.floor(Math.random() * 4)];
    if (name.includes('contin')) return ['Europe', 'North America', 'Asia Pacific'][Math.floor(Math.random() * 3)];
    if (name.includes('product')) return ['Sensor Kit', 'Gateway', 'Analytics Seat', 'Drone Unit'][Math.floor(Math.random() * 4)];
    if (name.includes('channel')) return ['Search', 'Social', 'Email', 'Partner'][Math.floor(Math.random() * 4)];
    return 'sample';
  }

  async function appendSampleRow(table, epoch) {
    const cols = schemaColumns(table.schema);
    const row = cols.map(sampleValueFor);
    try {
      const result = await api('POST', '/api/lake/tables/' + encodeURIComponent(table.database) + '/' + encodeURIComponent(table.name) + '/rows', {
        rows: [row],
        mode: 'append',
      });
      toast('Appended 1 row · now v' + (result.version != null ? result.version : table.version + 1), 'success', 'Delta commit');
      await refreshWorkspace(false);
      if (app.epoch !== epoch) return;
      if (app.ui.lake.db === table.database && app.ui.lake.table === table.name) {
        const latest = tableFor(table.database, table.name) || table;
        const detail = $('#lake-detail');
        if (detail) renderLakeDetail(detail, latest, epoch);
        const tree = $('.tree-panel');
        if (tree) renderTreeRows($('.tree-scroll', tree), app.state.lake.databases, app.state.lake.tables, table.database, table.name, epoch);
      }
    } catch (error) {
      toast(error.message || 'Could not append a row', 'error', 'Append failed');
    }
  }

  async function copyTableCsv(table, button) {
    if (button) button.dataset.loading = 'true';
    try {
      const csv = await apiText('GET', '/api/lake/tables/' + encodeURIComponent(table.database) + '/' + encodeURIComponent(table.name) + '/csv');
      const ok = await copyText(csv);
      toast(ok ? 'Copied ' + table.database + '.' + table.name + ' as CSV (' + fmtInt(table.row_count) + ' rows).' : 'Clipboard unavailable.', ok ? 'success' : 'error', ok ? 'CSV copied' : 'Copy failed');
    } catch (error) {
      toast(error.message || 'CSV export failed', 'error', 'Export failed');
    } finally {
      if (button) button.dataset.loading = 'false';
    }
  }

  async function deleteTable(table, epoch) {
    if (!guardCapability('write')) return;
    const ok = await confirmAction({
      title: 'Delete ' + table.database + '.' + table.name + '?',
      message: 'This removes the Delta table directory and every commit.',
      detail: 'Streams and pipelines that reference this table will fail on their next run. This cannot be undone.',
      confirmLabel: 'Delete table',
    });
    if (!ok) return;
    try {
      await api('DELETE', '/api/lake/tables/' + encodeURIComponent(table.database) + '/' + encodeURIComponent(table.name));
      toast('Deleted ' + table.database + '.' + table.name, 'success', 'Table removed');
      storageSet('gc.lake.sql', '');
      storageSet('gc.lake.sql.table', '');
      await refreshWorkspace(false);
      if (app.epoch !== epoch) return;
      app.ui.lake.db = null; app.ui.lake.table = null; app.ui.lake.sql = '';
      syncParams({});
      reloadCurrentView();
    } catch (error) {
      toast(error.message || 'Could not delete table', 'error', 'Delete failed');
    }
  }

  function openNewTableDialog(epoch) {
    if (!guardCapability('write')) return;
    const state = app.state || { lake: { databases: [] } };
    const dbListId = 'db-list-' + uid('dl');
    const defaultDb = app.ui.lake.db
      || (state.lake.databases.includes('sales') ? 'sales' : (state.lake.databases[0] || 'sales'));
    const dbInput = el('input', { className: 'input mono', placeholder: 'sales', value: defaultDb, list: dbListId, 'aria-label': 'New table database' });
    const nameInput = el('input', { className: 'input mono', placeholder: 'orders', 'aria-label': 'New table name' });
    const columnsHost = el('div', { className: 'column-editor' });
    const errorHost = el('div', {});
    let rows = [{ name: 'id', type: 'string', nullable: false }];
    const types = ['string', 'long', 'double', 'boolean', 'date', 'timestamp', 'json'];

    const renderColumns = () => {
      clear(columnsHost);
      columnsHost.appendChild(el('div', { className: 'column-head' },
        el('span', { text: 'Name' }), el('span', { text: 'Type' }), el('span', { className: 'nullable-head', text: 'Null' }), el('span', {})
      ));
      rows.forEach((col, index) => {
        const name = el('input', {
          className: 'input mono', placeholder: 'column_name', value: col.name,
          'aria-label': 'Column ' + (index + 1) + ' name',
          onInput: (event) => { rows[index].name = event.target.value; },
        });
        const type = el('select', {
          className: 'select', 'aria-label': 'Column ' + (index + 1) + ' type',
          onChange: (event) => { rows[index].type = event.target.value; },
        }, types.map((t) => el('option', { value: t, selected: t === col.type, text: t })));
        const nullable = el('input', {
          type: 'checkbox', checked: col.nullable !== false,
          'aria-label': 'Column ' + (index + 1) + ' nullable',
          onChange: (event) => { rows[index].nullable = event.target.checked; },
        });
        columnsHost.appendChild(el('div', { className: 'column-row' },
          name, type,
          el('label', { className: 'checkbox nullable-cell', title: 'Nullable' }, nullable),
          el('button', {
            className: 'icon-btn', type: 'button', 'aria-label': 'Remove column',
            disabled: rows.length <= 1,
            onClick: () => { rows.splice(index, 1); renderColumns(); },
          }, icon('trash'))
        ));
      });
      columnsHost.appendChild(el('button', {
        className: 'btn btn-sm btn-ghost repeater-add', type: 'button',
        onClick: () => { rows.push({ name: '', type: 'string', nullable: true }); renderColumns(); },
      }, icon('plus'), 'Add column'));
    };
    renderColumns();

    const body = el('div', { className: 'form-stack' },
      el('div', { className: 'form-grid' },
        el('div', { className: 'field' },
          el('div', { className: 'field-label' }, 'Database ', el('span', { className: 'req', text: '*' })),
          dbInput,
          el('datalist', { id: dbListId }, state.lake.databases.map((db) => el('option', { value: db })))
        ),
        el('div', { className: 'field' },
          el('div', { className: 'field-label' }, 'Table ', el('span', { className: 'req', text: '*' })),
          nameInput
        )
      ),
      el('div', { className: 'field' },
        el('div', { className: 'field-label', text: 'Columns' }),
        columnsHost,
        el('div', { className: 'field-hint', text: 'Types are mapped to Delta/Parquet. A new database is created when needed.' })
      ),
      errorHost
    );
    const dialog = showDialog({
      title: 'New Delta table',
      subtitle: 'The schema is committed to _delta_log immediately. Rows can be appended after creation.',
      body,
      note: 'Stored locally under <root>/warehouse',
      actions: [
        { label: 'Cancel', className: 'btn-ghost', onClick: () => dialog.close() },
        {
          label: 'Create table', className: 'btn-primary',
          onClick: async () => {
            const database = dbInput.value.trim();
            const name = nameInput.value.trim();
            const errors = [];
            if (!database) errors.push('database');
            if (!name) errors.push('table name');
            const clean = rows.filter((r) => r.name.trim());
            if (!clean.length) errors.push('at least one column');
            if (new Set(clean.map((r) => r.name.trim().toLowerCase())).size !== clean.length) errors.push('unique column names');
            clear(errorHost);
            if (errors.length) {
              errorHost.appendChild(el('div', { className: 'form-error' }, icon('alert'), el('span', { text: 'Provide ' + errors.join(', ') + '.' })));
              return;
            }
            const btn = dialog.footer.querySelector('.btn-primary');
            if (btn) btn.dataset.loading = 'true';
            try {
              await api('POST', '/api/lake/tables', {
                database,
                table: name,
                columns: clean.map((r) => ({ name: r.name.trim(), type: r.type, data_type: r.type, nullable: r.nullable !== false })),
              });
              dialog.close();
              toast('Created ' + database + '.' + name, 'success', 'Delta table');
              await refreshWorkspace(false);
              if (app.epoch !== epoch) return;
              app.ui.lake.db = database; app.ui.lake.table = name;
              app.ui.lake.sql = defaultSql(database, name);
              storageSet('gc.lake.sql', app.ui.lake.sql);
              storageSet('gc.lake.sql.table', database + '.' + name);
              syncParams({ db: database, t: name });
              reloadCurrentView();
            } catch (error) {
              clear(errorHost);
              errorHost.appendChild(el('div', { className: 'form-error' }, icon('alert'), el('span', { text: error.message || 'Could not create table.' })));
              if (btn) btn.dataset.loading = 'false';
            }
          },
        },
      ],
      onClose: () => { if (nameInput) nameInput.focus(); },
    });
    setTimeout(() => nameInput.focus(), 30);
  }

  /* ======================================================================
     Section 11 — Pipelines
     ====================================================================== */

  function renderPipelinesView(main) {
    const view = el('div', { className: 'view view-fill' });
    view.appendChild(el('div', { className: 'view-head' },
      el('div', {},
        el('div', { className: 'view-title-row' }, el('h1', { className: 'view-title', text: 'Pipelines' }),
          el('span', { className: 'badge badge-2', text: 'Editable DAG' })),
        el('div', { className: 'view-sub', text: 'Every node is a JSON object with its own config, inputs, position and last-run stats. Open any node and edit it without regenerating the graph.' })
      ),
      el('div', { className: 'view-actions' },
        gateButton(el('button', { className: 'btn btn-primary', type: 'button', onClick: () => openNewPipelineDialog(app.epoch) }, icon('plus'), 'New pipeline'), 'write', 'create pipelines')
      )
    ));

    const pipesReadOnly = readOnlyBanner('write');
    if (pipesReadOnly) view.appendChild(pipesReadOnly);

    const layout = el('div', { className: 'pipes-layout' });
    const listPanel = el('div', { className: 'panel pipe-list', id: 'pipe-list' });
    const workspace = el('div', { className: 'pipeline-main', id: 'pipe-main' });
    layout.append(listPanel, workspace);
    view.appendChild(layout);
    main.appendChild(view);

    app.ui.pipes.list = app.state ? app.state.pipelines.slice() : [];
    renderPipelineList(listPanel);
    loadPipelineSelection(app.epoch);
  }

  function renderPipelineList(host) {
    const list = app.ui.pipes.list || [];
    clear(host);
    const head = el('div', { className: 'pipe-list-head' },
      gateButton(el('button', { className: 'btn btn-sm', type: 'button', onClick: () => openNewPipelineDialog(app.epoch) }, icon('plus'), 'New pipeline'), 'write', 'create pipelines'),
      el('div', { className: 'field-hint', text: list.length + ' pipelines · click one to open' })
    );
    host.appendChild(head);
    const scroll = el('div', { className: 'pipe-list-scroll' });
    if (!list.length) {
      scroll.appendChild(el('div', { className: 'empty', style: { padding: '26px 12px' } },
        el('div', { className: 'empty-text', text: 'No pipelines yet. Create one, or describe a pipeline in the canvas bar.' })
      ));
    }
    for (const summary of list) {
      const active = summary.id === app.ui.pipes.id;
      const status = summary.last_run || 'not run';
      const button = el('button', {
        className: 'pipe-item' + (active ? ' active' : ''),
        type: 'button',
        'aria-current': active ? 'true' : null,
        onClick: () => selectPipeline(summary.id, null, app.epoch),
      },
        el('span', { className: 'pipe-name' }, icon('pipeline'), el('span', { text: summary.name }), statusDot(summary.last_run)),
        el('span', { className: 'pipe-meta', text: (summary.node_count || 0) + ' nodes · ' + (summary.updated_at ? relTime(summary.updated_at) : 'draft') + ' · ' + status })
      );
      scroll.appendChild(button);
    }
    host.appendChild(scroll);
  }

  async function loadPipelineList(epoch) {
    try {
      const raw = await api('GET', '/api/pipelines');
      if (app.epoch !== epoch) return;
      app.ui.pipes.list = (raw || []).map((p) => ({
        id: String(p.id || ''),
        name: p.name || 'Untitled pipeline',
        description: p.description || '',
        node_count: Number(p.node_count != null ? p.node_count : p.nodeCount) || 0,
        updated_at: p.updated_at || p.updatedAt || 0,
        last_run: p.last_run || p.lastRun || null,
      }));
      const host = $('#pipe-list');
      if (host) renderPipelineList(host);
    } catch (error) {
      if (app.epoch === epoch) toast(error.message || 'Could not list pipelines', 'error', 'Pipeline list');
    }
  }

  async function loadPipelineSelection(epoch) {
    const host = $('#pipe-main');
    if (!host) return;
    clear(host);
    host.appendChild(makeSkeleton(6));
    await loadPipelineList(epoch);
    if (app.epoch !== epoch) return;
    const list = app.ui.pipes.list;
    let id = app.params.p || app.ui.pipes.id || (list[0] && list[0].id);
    if (!id || !list.some((p) => p.id === id)) id = list[0] ? list[0].id : null;
    app.ui.pipes.id = id;
    if (!id) {
      app.ui.pipes.pipeline = null;
      app.ui.pipes.node = null;
      app.ui.pipes.run = null;
      renderPipelineWorkspace(host, null, epoch);
      return;
    }
    try {
      const raw = await api('GET', '/api/pipelines/' + encodeURIComponent(id));
      if (app.epoch !== epoch) return;
      const pipeline = normalizePipeline(raw);
      app.ui.pipes.pipeline = pipeline;
      const nodeParam = app.params.node;
      const keepNode = app.ui.pipes.node && pipeline.nodes.some((n) => n.id === app.ui.pipes.node) ? app.ui.pipes.node : null;
      const nextNode = nodeParam && pipeline.nodes.some((n) => n.id === nodeParam) ? nodeParam : keepNode;
      app.ui.pipes.node = nextNode || null;
      app.ui.pipes.run = pipeline.last_run ? normalizeRun(pipeline.last_run) : null;
      setNodeDraft();
      syncParams(Object.assign({ p: id }, app.ui.pipes.node ? { node: app.ui.pipes.node } : {}));
      renderPipelineWorkspace(host, pipeline, epoch);
      const listHost = $('#pipe-list');
      if (listHost) renderPipelineList(listHost);
    } catch (error) {
      if (app.epoch !== epoch) return;
      clear(host);
      host.appendChild(el('div', { className: 'empty' },
        el('div', { className: 'empty-icon' }, icon('alert')),
        el('div', { className: 'empty-title', text: 'Could not open pipeline' }),
        el('div', { className: 'empty-text', text: error.message || String(error) }),
        el('div', { className: 'empty-actions' },
          el('button', { className: 'btn', type: 'button', onClick: () => loadPipelineSelection(epoch) }, icon('refresh'), 'Retry'))
      ));
    }
  }

  function setNodeDraft() {
    const node = currentNode();
    if (!node) { app.ui.pipes.draft = null; app.ui.pipes.rawText = ''; return; }
    app.ui.pipes.draft = { name: node.name, config: clone(node.config || {}) };
    app.ui.pipes.rawText = JSON.stringify(node.config || {}, null, 2);
  }

  function currentNode() {
    const pipeline = app.ui.pipes.pipeline;
    if (!pipeline || !app.ui.pipes.node) return null;
    return pipeline.nodes.find((n) => n.id === app.ui.pipes.node) || null;
  }

  function renderPipelineWorkspace(host, pipeline, epoch) {
    if (!host) host = $('#pipe-main');
    if (!host) return;
    const shell = $('#app');
    if (shell) shell.classList.toggle('has-inspector', app.view === 'pipelines' && !!app.ui.pipes.node && !!currentNode());
    const previousScroll = host.querySelector('.canvas-scroll');
    const scrollLeft = previousScroll ? previousScroll.scrollLeft : 0;
    const scrollTop = previousScroll ? previousScroll.scrollTop : 0;
    clear(host);
    if (!pipeline) {
      host.appendChild(el('div', { className: 'canvas-empty', style: { flex: '1 1 auto' } },
        el('div', { className: 'empty-icon' }, icon('pipeline')),
        el('div', { className: 'empty-title', text: app.ui.pipes.list.length ? 'Choose a pipeline' : 'Your first pipeline' }),
        el('div', { className: 'empty-text', text: app.ui.pipes.list.length ? 'Select a pipeline on the left to inspect its nodes.' : 'Pipelines are DAGs of inspectable nodes. Create one, then add sources, transforms and sinks — or describe what you want in natural language.' }),
        el('div', { className: 'empty-actions' },
          el('button', { className: 'btn btn-primary', type: 'button', onClick: () => openNewPipelineDialog(epoch) }, icon('plus'), 'New pipeline')
        )
      ));
      return;
    }

    const run = app.ui.pipes.run && app.ui.pipes.run.pipeline_id === pipeline.id ? app.ui.pipes.run : null;
    const runMap = new Map((run ? run.nodes : []).map((n) => [n.node_id, n]));

    const planInput = el('input', {
      className: 'input', type: 'text', placeholder: 'Describe a pipeline… e.g. daily revenue from sales by continent',
      'aria-label': 'Describe a pipeline in natural language',
    });
    const planButton = gateButton(el('button', { className: 'btn', type: 'button', onClick: () => submitPipelinePlan(planInput, epoch) }, icon('wand'), 'Plan'), 'write', 'plan pipelines');
    const planForm = el('form', {
      className: 'nl-bar',
      onSubmit: (event) => { event.preventDefault(); submitPipelinePlan(planInput, epoch); },
    }, planInput, planButton);

    const addButton = gateButton(el('button', {
      className: 'btn', type: 'button',
      onClick: (event) => openAddNodeMenu(event.currentTarget, epoch),
    }, icon('plus'), 'Add node'), 'write', 'edit pipeline nodes');

    const runButton = gateButton(el('button', {
      className: 'btn btn-primary', type: 'button', disabled: !pipeline.nodes.length || app.ui.pipes.runBusy,
      onClick: () => runPipelineNow(epoch),
    }, icon('play'), app.ui.pipes.runBusy ? 'Running…' : 'Run'), 'run', 'run pipelines');

    const pipelineSelect = el('select', {
      className: 'select pipeline-mobile-select', 'aria-label': 'Switch pipeline',
      onChange: (event) => selectPipeline(event.target.value, null, epoch),
    }, (app.ui.pipes.list || []).map((summary) => el('option', {
      value: summary.id, selected: summary.id === pipeline.id, text: summary.name,
    })));

    const toolbar = el('div', { className: 'canvas-toolbar' },
      el('div', { className: 'pipeline-title' },
        el('span', { className: 'p-name', text: pipeline.name, title: pipeline.name }),
        el('span', { className: 'p-desc', text: pipeline.description || 'no description', title: pipeline.description || '' })
      ),
      pipelineSelect,
      planForm,
      el('div', { className: 'toolbar-spacer' }),
      addButton,
      runButton
    );
    host.appendChild(toolbar);

    if (app.ui.pipes.runBusy) {
      host.appendChild(el('div', { className: 'run-banner running' },
        el('span', { className: 'spinner' }),
        el('span', { className: 'run-title', text: 'Running pipeline…' }),
        el('span', { className: 'run-meta', text: 'Executing nodes in topological order against the local lake.' })
      ));
    } else if (run) {
      host.appendChild(renderRunBanner(run));
    }

    const canvasBody = el('div', { className: 'canvas-body' });
    const scroll = el('div', { className: 'canvas-scroll' });
    const inner = el('div', { className: 'canvas-inner' });
    const maxX = pipeline.nodes.reduce((max, n) => Math.max(max, n.x + 196 + 70), 0);
    const maxY = pipeline.nodes.reduce((max, n) => Math.max(max, n.y + 74 + 70), 0);
    const inspectorPad = app.ui.pipes.node ? 340 : 40;
    const width = Math.max(920, maxX + inspectorPad);
    const height = Math.max(440, maxY);
    inner.style.width = width + 'px';
    inner.style.height = height + 'px';
    const edgeSvg = svgEl('svg', { class: 'edge-layer', width, height, 'aria-hidden': 'true' });
    inner.appendChild(edgeSvg);

    if (!pipeline.nodes.length) {
      inner.appendChild(el('div', { className: 'canvas-empty', style: { position: 'absolute', inset: '0', minHeight: '0' } },
        el('div', { className: 'empty-icon' }, icon('pipeline')),
        el('div', { className: 'empty-title', text: 'This pipeline has no nodes' }),
        el('div', { className: 'empty-text', text: 'Add a source to read Delta data, then filters, aggregates and a sink. Or describe the pipeline and let Studio plan it.' }),
        el('div', { className: 'empty-actions' },
          el('button', { className: 'btn btn-primary', type: 'button', onClick: (event) => openAddNodeMenu(event.currentTarget, epoch) }, icon('plus'), 'Add source'),
          el('button', { className: 'btn', type: 'button', onClick: () => planInput.focus() }, icon('wand'), 'Describe it')
        )
      ));
    }

    for (const node of pipeline.nodes) {
      inner.appendChild(buildPipelineNode(node, pipeline, runMap, epoch));
    }
    scroll.appendChild(inner);
    canvasBody.appendChild(scroll);

    if (app.ui.pipes.node) {
      const node = currentNode();
      if (node) canvasBody.appendChild(buildInspector(pipeline, node, epoch));
    }

    if (pipeline.nodes.length) {
      canvasBody.appendChild(el('div', { className: 'canvas-hint' },
        'Drag a node to move · click to edit · ', el('kbd', { text: 'scroll' }), ' to pan'
      ));
      host.appendChild(canvasBody);
      drawPipelineEdges(edgeSvg, pipeline, runMap, app.ui.pipes.node);
      const selectedNode = pipeline.nodes.find((n) => n.id === app.ui.pipes.node);
      if (selectedNode) {
        scroll.scrollLeft = Math.max(0, selectedNode.x - 28);
        scroll.scrollTop = Math.max(0, selectedNode.y - 28);
      } else {
        scroll.scrollLeft = scrollLeft;
        scroll.scrollTop = scrollTop;
      }
    } else {
      host.appendChild(canvasBody);
    }
  }

  function buildPipelineNode(node, pipeline, runMap, epoch) {
    const meta = KIND_META[node.kind] || KIND_META.source;
    const result = runMap.get(node.id);
    const nodeEl = el('div', {
      className: 'pipe-node' + (node.id === app.ui.pipes.node ? ' selected' : '') + (result ? ' status-' + result.status : ''),
      dataset: { nodeId: node.id },
      style: { left: node.x + 'px', top: node.y + 'px', '--node-color': meta.color },
      title: node.name,
      role: 'button',
      tabindex: '0',
      'aria-label': 'Edit ' + node.name + ' node (' + meta.label + ')',
      onKeydown: (event) => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          selectPipelineNode(node.id, epoch);
        }
      },
    });
    const head = el('div', { className: 'node-head' },
      kindBadge(node.kind),
      el('span', { className: 'node-name', text: node.name })
    );
    nodeEl.appendChild(el('div', { className: 'node-ports' }, el('span', { className: 'node-port' }), el('span', { className: 'node-port' })));
    nodeEl.appendChild(head);
    nodeEl.appendChild(el('div', { className: 'node-body' },
      el('div', { className: 'node-sub', text: nodeConfigSummary(node), title: nodeConfigSummary(node) }),
      result ? el('div', { className: 'node-stats' },
        el('span', { className: 'node-stat' }, 'in ', el('strong', { text: fmtCompact(result.rows_in) })),
        el('span', { className: 'node-stat' }, 'out ', el('strong', { text: fmtCompact(result.rows_out) })),
        el('span', { className: 'node-stat ' + (result.status === 'ok' ? 'ok' : result.status === 'error' ? 'error' : ''), text: result.status === 'ok' ? fmtMs(result.ms) : result.status })
      ) : el('div', { className: 'node-stats' },
        el('span', { className: 'node-stat', text: node.inputs.length ? node.inputs.join(' + ') : 'root node' })
      )
    ));
    nodeEl.appendChild(el('div', { className: 'node-footer' },
      el('span', { className: 'node-id', text: node.id }),
      el('span', { className: 'node-foot-actions' }, icon('chevron-right'))
    ));

    nodeEl.addEventListener('click', (event) => {
      if (nodeEl.dataset.suppress === '1') return;
      if (event.target.closest('button')) return;
      selectPipelineNode(node.id, epoch);
    });

    let drag = null;
    head.addEventListener('pointerdown', (event) => {
      if (event.button !== 0) return;
      event.preventDefault();
      const startX = event.clientX;
      const startY = event.clientY;
      const startNodeX = node.x;
      const startNodeY = node.y;
      drag = { startX, startY, startNodeX, startNodeY, moved: false };
      head.setPointerCapture(event.pointerId);
      nodeEl.classList.add('dragging');
      const onMove = (moveEvent) => {
        if (!drag) return;
        const dx = moveEvent.clientX - drag.startX;
        const dy = moveEvent.clientY - drag.startY;
        if (Math.abs(dx) + Math.abs(dy) > 3) drag.moved = true;
        node.x = Math.max(4, drag.startNodeX + dx);
        node.y = Math.max(4, drag.startNodeY + dy);
        nodeEl.style.left = node.x + 'px';
        nodeEl.style.top = node.y + 'px';
        const svg = $('.edge-layer', $('.canvas-inner'));
        if (svg) drawPipelineEdges(svg, pipeline, runMap, app.ui.pipes.node);
      };
      const onUp = async (upEvent) => {
        head.removeEventListener('pointermove', onMove);
        head.removeEventListener('pointerup', onUp);
        head.removeEventListener('pointercancel', onUp);
        nodeEl.classList.remove('dragging');
        if (!drag) return;
        const moved = drag.moved;
        drag = null;
        if (!moved) return;
        nodeEl.dataset.suppress = '1';
        setTimeout(() => { delete nodeEl.dataset.suppress; }, 80);
        try {
          const raw = await api('PATCH', '/api/pipelines/' + encodeURIComponent(pipeline.id) + '/nodes/' + encodeURIComponent(node.id), {
            x: Math.round(node.x), y: Math.round(node.y),
          });
          if (app.epoch !== epoch) return;
          const next = normalizePipeline(raw);
          app.ui.pipes.pipeline = next;
          const latestNode = next.nodes.find((n) => n.id === node.id);
          if (latestNode) { node.x = latestNode.x; node.y = latestNode.y; }
          const svg = $('.edge-layer', $('.canvas-inner'));
          if (svg) drawPipelineEdges(svg, next, runMap, app.ui.pipes.node);
        } catch (error) {
          toast(error.message || 'Could not save node position', 'error', 'Move failed');
        }
      };
      head.addEventListener('pointermove', onMove);
      head.addEventListener('pointerup', onUp);
      head.addEventListener('pointercancel', onUp);
    });
    return nodeEl;
  }

  function drawPipelineEdges(svg, pipeline, runMap, selectedId) {
    clear(svg);
    const defs = svgEl('defs');
    const marker = svgEl('marker', {
      id: 'edge-arrow', viewBox: '0 0 10 10', refX: '8', refY: '5',
      markerWidth: '7', markerHeight: '7', orient: 'auto-start-reverse',
    });
    marker.appendChild(svgEl('path', { d: 'M 0 0 L 10 5 L 0 10 z', fill: '#3b5169' }));
    defs.appendChild(marker);
    svg.appendChild(defs);
    for (const node of pipeline.nodes) {
      const edgeInputs = node.inputs.slice();
      if (node.kind === 'join' && node.config && node.config.with && !edgeInputs.includes(node.config.with)) {
        edgeInputs.push(node.config.with);
      }
      for (const inputId of edgeInputs) {
        const source = pipeline.nodes.find((n) => n.id === inputId);
        if (!source) continue;
        const x1 = source.x + 196;
        const y1 = source.y + 38;
        const x2 = node.x;
        const y2 = node.y + 38;
        const bend = Math.max(30, Math.abs(x2 - x1) * 0.45);
        const back = x2 < x1 - 20;
        const result = runMap.get(source.id);
        const active = selectedId && (selectedId === node.id || selectedId === source.id);
        const status = result ? result.status : '';
        const sx = source.x + 98;
        const sy = source.y + 112;
        const tx = node.x + 98;
        const ty = node.y - 4;
        const d = back
          ? 'M ' + sx + ' ' + sy + ' C ' + sx + ' ' + (sy + 70) + ', ' + tx + ' ' + (ty - 70) + ', ' + tx + ' ' + ty
          : 'M ' + x1 + ' ' + y1 + ' C ' + (x1 + bend) + ' ' + y1 + ', ' + (x2 - bend) + ' ' + y2 + ', ' + x2 + ' ' + y2;
        svg.appendChild(svgEl('path', {
          class: 'edge-path' + (active ? ' active' : '') + (status === 'ok' ? ' ok' : status === 'error' ? ' error' : ''),
          d,
          'marker-end': 'url(#edge-arrow)',
        }));
      }
    }
  }

  function renderRunBanner(run) {
    const ok = run.status === 'ok';
    const duration = Math.max(0, toMs(run.finished_at) - toMs(run.started_at));
    const failed = run.nodes.filter((n) => n.status === 'error').length;
    const skipped = run.nodes.filter((n) => n.status === 'skipped').length;
    const rows = run.nodes.reduce((sum, n) => sum + n.rows_out, 0);
    return el('div', { className: 'run-banner' + (ok ? '' : ' error') },
      icon(ok ? 'check-circle' : 'alert'),
      el('span', { className: 'run-title', text: ok ? 'Run succeeded' : 'Run failed' }),
      el('span', { className: 'run-meta', text: fmtMs(duration) + ' · ' + (run.nodes.length - failed - skipped) + ' ok' + (failed ? ' · ' + failed + ' failed' : '') + (skipped ? ' · ' + skipped + ' skipped' : '') }),
      el('span', { className: 'run-stats' },
        el('span', {}, 'rows ', el('b', { text: fmtCompact(rows) })),
        el('span', {}, 'nodes ', el('b', { text: String(run.nodes.length) })),
        el('span', { className: 'field-hint', text: run.finished_at ? relTime(run.finished_at) : '' })
      ),
      el('button', { className: 'btn btn-sm btn-ghost', type: 'button', onClick: () => showRunDetails(run) }, 'Details', icon('chevron-right'))
    );
  }

  function showRunDetails(run) {
    const columns = [
      { name: 'Node', data_type: 'string' }, { name: 'Kind', data_type: 'string' },
      { name: 'Status', data_type: 'string' }, { name: 'In', data_type: 'long' },
      { name: 'Out', data_type: 'long' }, { name: 'ms', data_type: 'long' }, { name: 'Error', data_type: 'string' },
    ];
    const rows = run.nodes.map((n) => [n.name, n.kind, n.status, n.rows_in, n.rows_out, n.ms, n.error || '']);
    const body = el('div', {},
      el('div', { className: 'form-stack' },
        el('div', { className: 'schema-strip' },
          el('span', { className: okChip(run.status) }, statusDot(run.status), run.status),
          el('span', { className: 'chip' }, icon('clock'), fmtMs(Math.max(0, toMs(run.finished_at) - toMs(run.started_at)))),
          el('span', { className: 'chip' }, icon('rows'), fmtInt(run.nodes.reduce((s, n) => s + n.rows_out, 0)) + ' rows out'),
          run.message ? el('span', { className: 'chip chip-red', text: run.message }) : null
        ),
        normalizedCells(columns, rows, { maxHeight: 360 })
      )
    );
    showDialog({
      title: 'Run details',
      subtitle: 'Topological execution · per-node stats are stored with the run',
      wide: true,
      body,
      actions: [{ label: 'Close', className: 'btn-primary', onClick: () => { const d = $('dialog[open]'); if (d) d.close(); } }],
    });
  }

  function okChip(status) {
    return 'chip ' + (status === 'ok' ? 'chip-green' : status === 'error' ? 'chip-red' : '');
  }

  function selectPipeline(id, nodeId, epoch) {
    app.ui.pipes.id = id;
    app.ui.pipes.node = nodeId || null;
    syncParams(Object.assign({ p: id }, nodeId ? { node: nodeId } : {}));
    (async () => {
      const host = $('#pipe-main');
      if (!host) return;
      clear(host);
      host.appendChild(makeSkeleton(6));
      try {
        const raw = await api('GET', '/api/pipelines/' + encodeURIComponent(id));
        if (app.epoch !== epoch) return;
        const pipeline = normalizePipeline(raw);
        app.ui.pipes.pipeline = pipeline;
        app.ui.pipes.node = nodeId && pipeline.nodes.some((n) => n.id === nodeId) ? nodeId : null;
        app.ui.pipes.run = pipeline.last_run ? normalizeRun(pipeline.last_run) : null;
        setNodeDraft();
        renderPipelineWorkspace(host, pipeline, epoch);
        const listHost = $('#pipe-list');
        if (listHost) renderPipelineList(listHost);
      } catch (error) {
        if (app.epoch !== epoch) return;
        toast(error.message || 'Could not open pipeline', 'error', 'Pipeline');
      }
    })();
  }

  function selectPipelineNode(nodeId, epoch) {
    const pipeline = app.ui.pipes.pipeline;
    if (!pipeline) return;
    app.ui.pipes.node = nodeId || null;
    setNodeDraft();
    app.ui.pipes.tab = 'config';
    syncParams(Object.assign({ p: pipeline.id }, nodeId ? { node: nodeId } : {}));
    renderPipelineWorkspace($('#pipe-main'), pipeline, epoch);
  }

  function refreshInspector() {
    const old = $('.inspector');
    if (!old) return;
    const pipeline = app.ui.pipes.pipeline;
    const node = currentNode();
    if (!pipeline || !node) return;
    const scroll = $('.inspector-body', old);
    const scrollTop = scroll ? scroll.scrollTop : 0;
    const next = buildInspector(pipeline, node, app.epoch);
    old.replaceWith(next);
    const nextScroll = $('.inspector-body', next);
    if (nextScroll) nextScroll.scrollTop = scrollTop;
  }

  function buildInspector(pipeline, node, epoch) {
    const draft = app.ui.pipes.draft || { name: node.name, config: clone(node.config) };
    app.ui.pipes.draft = draft;
    const inspector = el('aside', { className: 'inspector', 'aria-label': 'Node inspector' });
    const head = el('div', { className: 'inspector-head' },
      el('div', { className: 'inspector-title' },
        el('div', { className: 'i-name', text: node.name }),
        el('div', { className: 'i-sub' }, kindBadge(node.kind), el('span', { className: 'field-hint mono', text: node.id }))
      ),
      el('button', {
        className: 'icon-btn', type: 'button', 'aria-label': 'Close inspector',
        onClick: () => {
          app.ui.pipes.node = null;
          syncParams({ p: pipeline.id });
          renderPipelineWorkspace($('#pipe-main'), pipeline, epoch);
        },
      }, icon('close'))
    );
    inspector.appendChild(head);

    const tabs = el('div', { className: 'inspector-tabs', role: 'tablist', 'aria-label': 'Node editor' });
    for (const [key, label] of [['config', 'Configure'], ['raw', 'Raw JSON']]) {
      tabs.appendChild(el('button', {
        className: 'inspector-tab' + (app.ui.pipes.tab === key ? ' active' : ''),
        type: 'button', role: 'tab', 'aria-selected': app.ui.pipes.tab === key ? 'true' : 'false',
        tabindex: app.ui.pipes.tab === key ? '0' : '-1',
        onClick: () => {
          if (key === 'raw') app.ui.pipes.rawText = JSON.stringify(draft.config || {}, null, 2);
          app.ui.pipes.tab = key;
          refreshInspector();
        },
      }, label));
    }
    tabs.addEventListener('keydown', (event) => {
      if (!['ArrowLeft', 'ArrowRight'].includes(event.key)) return;
      const list = $$('[role="tab"]', tabs);
      const current = list.indexOf(document.activeElement);
      if (current < 0) return;
      event.preventDefault();
      const next = (current + (event.key === 'ArrowRight' ? 1 : -1) + list.length) % list.length;
      list[next].focus();
      list[next].click();
    });
    inspector.appendChild(tabs);

    const body = el('div', { className: 'inspector-body' });
    if (app.ui.pipes.tab === 'raw') {
      const textarea = el('textarea', {
        className: 'textarea mono raw-editor', spellcheck: 'false',
        'aria-label': 'Raw node config JSON', value: app.ui.pipes.rawText,
      });
      textarea.addEventListener('input', () => { app.ui.pipes.rawText = textarea.value; app.ui.pipes.rawError = ''; });
      body.appendChild(el('div', { className: 'form-stack' },
        el('div', { className: 'field-hint', text: 'Edit the config object directly. The node id, kind and inputs are fixed by the DAG; config is free-form JSON.' }),
        textarea,
        app.ui.pipes.rawError ? el('div', { className: 'form-error' }, icon('alert'), el('span', { text: app.ui.pipes.rawError })) : null
      ));
    } else {
      body.appendChild(el('div', { className: 'inspector-section' },
        el('div', { className: 'field-label', text: 'Name' }),
        el('input', {
          className: 'input', value: draft.name, 'aria-label': 'Node name',
          onInput: (event) => { draft.name = event.target.value; },
        })
      ));
      body.appendChild(el('div', { className: 'inspector-section' },
        el('div', { className: 'inspector-section-title', text: 'Inputs' }),
        el('div', { className: 'input-chips' },
          node.inputs.length
            ? node.inputs.map((inputId) => {
              const input = pipeline.nodes.find((n) => n.id === inputId);
              return el('span', { className: 'input-chip' }, icon('arrow-right'), input ? input.name : inputId);
            })
            : el('span', { className: 'field-hint', text: 'Root node · reads directly from the lake.' })
        )
      ));
      body.appendChild(buildNodeConfigForm(node, draft, pipeline, epoch));
      const runNode = app.ui.pipes.run && app.ui.pipes.run.pipeline_id === pipeline.id
        ? app.ui.pipes.run.nodes.find((r) => r.node_id === node.id) : null;
      body.appendChild(el('div', { className: 'inspector-section' },
        el('div', { className: 'inspector-section-title', text: 'Last run' }),
        runNode
          ? el('div', { className: 'run-node-list' },
            el('div', { className: 'run-node-row' },
              statusDot(runNode.status),
              el('span', { className: 'rn-name', text: runNode.status }),
              el('span', { className: 'rn-stats', text: 'in ' + fmtInt(runNode.rows_in) + ' · out ' + fmtInt(runNode.rows_out) + ' · ' + fmtMs(runNode.ms) })
            ),
            runNode.error ? el('div', { className: 'form-error' }, icon('alert'), el('span', { text: runNode.error })) : null
          )
          : el('span', { className: 'field-hint', text: 'Run this pipeline to capture per-node stats.' })
      ));
    }
    inspector.appendChild(body);

    const actions = el('div', { className: 'inspector-actions' },
      el('button', { className: 'btn btn-primary btn-sm', type: 'button', onClick: () => saveNode(epoch) }, icon('check'), 'Save node'),
      el('button', {
        className: 'btn btn-sm btn-ghost', type: 'button',
        onClick: () => { setNodeDraft(); app.ui.pipes.tab = 'config'; refreshInspector(); },
      }, 'Revert'),
      el('span', { className: 'danger-zone' },
        el('button', { className: 'btn btn-danger btn-sm', type: 'button', onClick: () => deleteNode(epoch) }, icon('trash'), 'Delete')
      )
    );
    inspector.appendChild(actions);
    return inspector;
  }

  function labeledField(label, control, hint, extraClass) {
    let labelNode;
    if (control && ['INPUT', 'SELECT', 'TEXTAREA'].includes(control.tagName)) {
      if (!control.id) control.id = uid('field');
      labelNode = el('label', { className: 'field-label', for: control.id, text: label });
    } else {
      labelNode = el('div', { className: 'field-label', text: label });
    }
    return el('div', { className: 'field ' + (extraClass || '') },
      labelNode,
      control,
      hint ? el('div', { className: 'field-hint', text: hint }) : null
    );
  }

  function buildNodeConfigForm(node, draft, pipeline, epoch) {
    const config = draft.config = draft.config || {};
    const wrap = el('div', { className: 'inspector-section config-list' });
    const databases = app.state ? app.state.lake.databases : [];

    if (node.kind === 'source') {
      if (!config.database) config.database = (app.state && app.state.lake.tables[0] && app.state.lake.tables[0].database) || 'sales';
      if (!config.table) config.table = (app.state && app.state.lake.tables[0] && app.state.lake.tables[0].name) || 'sales';
      if (config.limit == null) config.limit = 100000;
      const tableOptions = app.state ? app.state.lake.tables.filter((t) => t.database === config.database) : [];
      const dbSelect = el('select', {
        className: 'select', 'aria-label': 'Source database',
        onChange: (event) => {
          config.database = event.target.value;
          const first = app.state.lake.tables.find((t) => t.database === config.database);
          if (first) config.table = first.name;
          refreshInspector();
        },
      }, databases.map((db) => el('option', { value: db, selected: db === config.database, text: db })));
      const tableSelect = el('select', {
        className: 'select mono', 'aria-label': 'Source table',
        onChange: (event) => { config.table = event.target.value; },
      }, tableOptions.map((t) => el('option', { value: t.name, selected: t.name === config.table, text: t.name + ' · ' + fmtInt(t.row_count) })));
      wrap.append(
        labeledField('Database', dbSelect),
        labeledField('Table', tableSelect),
        labeledField('Row limit', el('input', {
          className: 'input mono', type: 'number', min: '1', value: config.limit,
          onChange: (event) => { config.limit = Number(event.target.value); },
        }), 'Reads at most this many rows before the first transform.')
      );
    } else if (node.kind === 'filter') {
      wrap.appendChild(labeledField('Expression', el('textarea', {
        className: 'textarea mono', rows: '3', value: config.expr || '',
        'aria-label': 'Filter expression',
        onInput: (event) => { config.expr = event.target.value; },
      }), 'SQL-like expression evaluated per row, e.g. total_sales > 100 and region = \'Europe\'.'));
    } else if (node.kind === 'select') {
      if (!Array.isArray(config.columns)) config.columns = [];
      wrap.appendChild(buildRepeater('Columns', config.columns, [
        { key: 'name', placeholder: 'name', mono: true },
        { key: 'expr', placeholder: 'expression', mono: true },
      ], () => {
        if (!config.columns.length) config.columns.push({ name: 'order_id', expr: 'order_id' });
        else config.columns.push({ name: '', expr: '' });
      }, () => refreshInspector()));
    } else if (node.kind === 'derive') {
      if (!config.name) config.name = 'new_column';
      if (!config.expr) config.expr = 'total_sales * 1.1';
      wrap.append(
        labeledField('New column', el('input', {
          className: 'input mono', value: config.name,
          onInput: (event) => { config.name = event.target.value; },
        })),
        labeledField('Expression', el('textarea', {
          className: 'textarea mono', rows: '3', value: config.expr,
          onInput: (event) => { config.expr = event.target.value; },
        }), 'Scalar expression evaluated per row.')
      );
    } else if (node.kind === 'aggregate') {
      if (!Array.isArray(config.group_by)) config.group_by = [];
      if (!Array.isArray(config.aggregations)) config.aggregations = [];
      wrap.appendChild(labeledField('Group by', el('input', {
        className: 'input mono', value: config.group_by.join(', '),
        placeholder: 'continent, year',
        onInput: (event) => {
          config.group_by = event.target.value.split(',').map((s) => s.trim()).filter(Boolean);
        },
      }), 'Comma-separated expressions.'));
      wrap.appendChild(buildRepeater('Aggregations', config.aggregations, [
        { key: 'name', placeholder: 'alias', mono: true },
        { key: 'func', type: 'select', options: ['sum', 'count', 'avg', 'min', 'max'], className: 'select' },
        { key: 'expr', placeholder: 'expression', mono: true },
      ], () => {
        config.aggregations.push({ name: 'row_count', func: 'count', expr: '*' });
      }, () => refreshInspector(), 3));
    } else if (node.kind === 'join') {
      const otherNodes = pipeline.nodes.filter((n) => n.id !== node.id);
      if (!config.how) config.how = 'inner';
      if (!Array.isArray(config.on)) config.on = [{ left: '', right: '' }];
      wrap.appendChild(labeledField('Join with', el('select', {
        className: 'select mono',
        onChange: (event) => { config.with = event.target.value; },
      }, el('option', { value: '', text: 'choose a node' }), otherNodes.map((n) => el('option', { value: n.id, selected: n.id === config.with, text: n.name + ' (' + n.id + ')' })))));
      wrap.appendChild(labeledField('How', el('select', {
        className: 'select',
        onChange: (event) => { config.how = event.target.value; },
      }, ['inner', 'left', 'right', 'full'].map((how) => el('option', { value: how, selected: how === config.how, text: how })))));
      wrap.appendChild(buildRepeater('On', config.on, [
        { key: 'left', placeholder: 'left column', mono: true },
        { key: 'right', placeholder: 'right column', mono: true },
      ], () => { config.on.push({ left: '', right: '' }); }, () => refreshInspector()));
    } else if (node.kind === 'dedupe') {
      if (!Array.isArray(config.keys)) config.keys = [];
      wrap.appendChild(labeledField('Keys', el('input', {
        className: 'input mono', value: config.keys.join(', '),
        onInput: (event) => { config.keys = event.target.value.split(',').map((s) => s.trim()).filter(Boolean); },
      }), 'Comma-separated key columns. The first row per key is kept.'));
    } else if (node.kind === 'sort') {
      if (!Array.isArray(config.by)) config.by = [];
      wrap.appendChild(buildRepeater('Sort by', config.by, [
        { key: 'expr', placeholder: 'expression', mono: true },
        { key: 'desc', type: 'select', options: [{ value: 'false', label: 'ascending' }, { value: 'true', label: 'descending' }], transform: (v) => v === 'true', render: (v) => v ? 'true' : 'false' },
      ], () => { config.by.push({ expr: '', desc: false }); }, () => refreshInspector(), 2, true));
    } else if (node.kind === 'limit') {
      if (config.n == null) config.n = 100;
      wrap.appendChild(labeledField('Rows', el('input', {
        className: 'input mono', type: 'number', min: '0', value: config.n,
        onChange: (event) => { config.n = Number(event.target.value); },
      }), 'Keeps the first n rows after the input.'));
    } else if (node.kind === 'sink') {
      if (!config.database) config.database = 'sales';
      if (!config.mode) config.mode = 'overwrite';
      const dbSelect = el('select', {
        className: 'select', 'aria-label': 'Sink database',
        onChange: (event) => { config.database = event.target.value; },
      }, databases.map((db) => el('option', { value: db, selected: db === config.database, text: db })));
      wrap.append(
        labeledField('Database', dbSelect),
        labeledField('Table', el('input', {
          className: 'input mono', value: config.table || '', placeholder: 'output_table',
          onInput: (event) => { config.table = event.target.value; },
        }), 'The table is created if it does not exist.'),
        labeledField('Mode', el('select', {
          className: 'select',
          onChange: (event) => { config.mode = event.target.value; },
        }, ['overwrite', 'append'].map((mode) => el('option', { value: mode, selected: mode === config.mode, text: mode }))))
      );
    }
    return wrap;
  }

  function buildRepeater(label, items, fields, onAdd, onChange, columns, sortSpecial) {
    const wrap = el('div', { className: 'inspector-section' },
      el('div', { className: 'inspector-section-title' },
        el('span', { text: label }),
        el('button', { className: 'btn btn-sm btn-ghost', type: 'button', onClick: () => { onAdd(); onChange(); } }, icon('plus'), 'Add')
      )
    );
    const list = el('div', { className: 'repeater' });
    if (!items.length) {
      list.appendChild(el('div', { className: 'field-hint', text: 'No entries yet.' }));
    }
    items.forEach((item, index) => {
      const row = el('div', { className: 'repeater-row ' + (columns === 3 ? 'three' : 'two') });
      for (const field of fields) {
        let control;
        const value = item[field.key];
        if (field.type === 'select') {
          const options = field.options.map((opt) => typeof opt === 'object' ? opt : { value: opt, label: opt });
          control = el('select', {
            className: 'select', 'aria-label': label + ' ' + field.key,
            onChange: (event) => {
              item[field.key] = field.transform ? field.transform(event.target.value) : event.target.value;
            },
          }, options.map((opt) => el('option', {
            value: opt.value, selected: String(opt.value) === String(field.render ? field.render(value) : value), text: opt.label,
          })));
        } else {
          control = el('input', {
            className: 'input' + (field.mono ? ' mono' : ''), value: value == null ? '' : value,
            placeholder: field.placeholder || '', 'aria-label': label + ' ' + field.key,
            onInput: (event) => { item[field.key] = event.target.value; },
          });
        }
        row.appendChild(control);
      }
      row.appendChild(el('button', {
        className: 'icon-btn', type: 'button', 'aria-label': 'Remove ' + label + ' entry',
        onClick: () => { items.splice(index, 1); onChange(); },
      }, icon('trash')));
      list.appendChild(row);
    });
    wrap.appendChild(list);
    return wrap;
  }

  async function saveNode(epoch) {
    if (!guardCapability('write')) return;
    const pipeline = app.ui.pipes.pipeline;
    const node = currentNode();
    const draft = app.ui.pipes.draft;
    if (!pipeline || !node || !draft) return;
    if (!draft.name.trim()) {
      toast('A node needs a name.', 'error', 'Name required');
      return;
    }
    let config = draft.config;
    if (app.ui.pipes.tab === 'raw') {
      try {
        const parsed = JSON.parse(app.ui.pipes.rawText);
        if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) throw new Error('Config must be a JSON object.');
        config = parsed;
        app.ui.pipes.rawError = '';
      } catch (error) {
        app.ui.pipes.rawError = error.message || 'Invalid JSON.';
        refreshInspector();
        return;
      }
    }
    const button = $('.inspector-actions .btn-primary');
    if (button) button.dataset.loading = 'true';
    try {
      const raw = await api('PATCH', '/api/pipelines/' + encodeURIComponent(pipeline.id) + '/nodes/' + encodeURIComponent(node.id), {
        name: draft.name.trim(),
        config,
      });
      if (app.epoch !== epoch) return;
      let next;
      if (raw && raw.nodes) next = normalizePipeline(raw);
      else next = normalizePipeline(await api('GET', '/api/pipelines/' + encodeURIComponent(pipeline.id)));
      app.ui.pipes.pipeline = next;
      const latestNode = next.nodes.find((n) => n.id === node.id);
      app.ui.pipes.draft = latestNode ? { name: latestNode.name, config: clone(latestNode.config) } : null;
      app.ui.pipes.rawText = latestNode ? JSON.stringify(latestNode.config || {}, null, 2) : '';
      app.ui.pipes.tab = 'config';
      renderPipelineWorkspace($('#pipe-main'), next, epoch);
      loadPipelineList(epoch);
      toast('Saved node ' + (latestNode ? latestNode.name : node.id), 'success', 'Node updated');
    } catch (error) {
      toast(error.message || 'Could not save node', 'error', 'Save failed');
    } finally {
      if (button) button.dataset.loading = 'false';
    }
  }

  async function deleteNode(epoch) {
    if (!guardCapability('write')) return;
    const pipeline = app.ui.pipes.pipeline;
    const node = currentNode();
    if (!pipeline || !node) return;
    const ok = await confirmAction({
      title: 'Delete node "' + node.name + '"?',
      message: 'This removes the node from the DAG and detaches it from downstream inputs.',
      detail: 'Other nodes keep their saved configuration. Nothing is written to the lake.',
      confirmLabel: 'Delete node',
    });
    if (!ok) return;
    try {
      const raw = await api('DELETE', '/api/pipelines/' + encodeURIComponent(pipeline.id) + '/nodes/' + encodeURIComponent(node.id));
      if (app.epoch !== epoch) return;
      const next = raw && raw.nodes ? normalizePipeline(raw) : normalizePipeline(await api('GET', '/api/pipelines/' + encodeURIComponent(pipeline.id)));
      app.ui.pipes.pipeline = next;
      app.ui.pipes.node = null;
      app.ui.pipes.run = app.ui.pipes.run && app.ui.pipes.run.pipeline_id === next.id ? app.ui.pipes.run : null;
      app.ui.pipes.draft = null;
      syncParams({ p: next.id });
      renderPipelineWorkspace($('#pipe-main'), next, epoch);
      loadPipelineList(epoch);
      toast('Deleted node ' + node.name, 'success', 'Pipeline updated');
    } catch (error) {
      toast(error.message || 'Could not delete node', 'error', 'Delete failed');
    }
  }

  function openAddNodeMenu(anchor, epoch) {
    if (!guardCapability('write')) return;
    const existing = $('.add-menu');
    if (existing) { existing.remove(); return; }
    const menu = el('div', { className: 'add-menu', role: 'menu', 'aria-label': 'Add node' });
    menu.appendChild(el('div', { className: 'menu-label', text: 'Add a node' }));
    for (const kind of KIND_ORDER) {
      const meta = KIND_META[kind];
      menu.appendChild(el('button', {
        className: 'menu-item', type: 'button', role: 'menuitem',
        onClick: () => { close(); addPipelineNode(kind, epoch); },
      },
        el('span', { className: 'kind-badge', dataset: { kind } }, icon(meta.icon), meta.label),
        el('span', { className: 'mi-copy' },
          el('span', { text: meta.label }),
          el('span', { className: 'mi-desc', text: meta.description })
        )
      ));
    }
    document.body.appendChild(menu);
    const rect = anchor.getBoundingClientRect();
    const width = 260;
    menu.style.left = Math.max(8, Math.min(rect.left, window.innerWidth - width - 12)) + 'px';
    const top = rect.bottom + 5 + menu.offsetHeight > window.innerHeight ? rect.top - menu.offsetHeight - 5 : rect.bottom + 5;
    menu.style.top = Math.max(8, top) + 'px';
    const close = () => {
      menu.remove();
      document.removeEventListener('pointerdown', outside, true);
      document.removeEventListener('keydown', onKey);
    };
    const outside = (event) => {
      if (menu.contains(event.target) || anchor.contains(event.target)) return;
      close();
    };
    const onKey = (event) => { if (event.key === 'Escape') close(); };
    menu.addEventListener('keydown', (event) => {
      if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
      event.preventDefault();
      const items = $$('.menu-item', menu);
      const current = items.indexOf(document.activeElement);
      let next = current;
      if (event.key === 'ArrowDown') next = (current + 1) % items.length;
      if (event.key === 'ArrowUp') next = (current - 1 + items.length) % items.length;
      if (event.key === 'Home') next = 0;
      if (event.key === 'End') next = items.length - 1;
      items[next].focus();
    });
    setTimeout(() => {
      document.addEventListener('pointerdown', outside, true);
      document.addEventListener('keydown', onKey);
      const first = $('.menu-item', menu);
      if (first) first.focus();
    }, 0);
  }

  function defaultNodeConfig(kind, pipeline, inputs) {
    const firstSource = pipeline.nodes.find((n) => n.kind === 'source');
    const fallback = (app.state && app.state.lake.tables[0]) || { database: 'sales', name: 'sales' };
    switch (kind) {
      case 'source': return { database: fallback.database, table: fallback.name, limit: 100000 };
      case 'filter': return { expr: 'total_sales > 100' };
      case 'select': return { columns: [{ name: '*', expr: '*' }] };
      case 'derive': return { name: 'new_column', expr: 'total_sales * 1.1' };
      case 'aggregate': return { group_by: ['continent'], aggregations: [{ name: 'revenue', func: 'sum', expr: 'total_sales' }] };
      case 'join': return { with: inputs[1] || '', on: [{ left: 'territory_key', right: 'territory_key' }], how: 'inner' };
      case 'dedupe': return { keys: ['order_id'] };
      case 'sort': return { by: [{ expr: 'revenue', desc: true }] };
      case 'limit': return { n: 100 };
      case 'sink': return { database: firstSource?.config?.database || fallback.database, table: 'pipeline_output', mode: 'overwrite' };
      default: return {};
    }
  }

  async function addPipelineNode(kind, epoch) {
    if (!guardCapability('write')) return;
    const pipeline = app.ui.pipes.pipeline;
    if (!pipeline) return;
    const selected = currentNode();
    const inputs = [];
    if (kind !== 'source') {
      if (selected) inputs.push(selected.id);
      else if (pipeline.nodes.length) inputs.push(pipeline.nodes[pipeline.nodes.length - 1].id);
      if (kind === 'join') {
        const second = pipeline.nodes.find((n) => n.id !== inputs[0] && n.kind === 'source') || pipeline.nodes.find((n) => n.id !== inputs[0]);
        if (second) inputs.push(second.id);
      }
    }
    const last = selected || pipeline.nodes[pipeline.nodes.length - 1];
    const node = {
      id: 'n_' + Date.now().toString(36) + Math.random().toString(36).slice(2, 4),
      name: KIND_META[kind].label,
      kind,
      inputs,
      config: defaultNodeConfig(kind, pipeline, inputs),
      x: last ? Math.max(20, last.x + 270) : 60,
      y: last ? Math.max(20, last.y) : 80,
    };
    try {
      const raw = await api('POST', '/api/pipelines/' + encodeURIComponent(pipeline.id) + '/nodes', node);
      if (app.epoch !== epoch) return;
      let next;
      if (raw && raw.nodes) next = normalizePipeline(raw);
      else next = normalizePipeline(await api('GET', '/api/pipelines/' + encodeURIComponent(pipeline.id)));
      app.ui.pipes.pipeline = next;
      const createdNode = next.nodes.find((n) => n.id === node.id) || next.nodes[next.nodes.length - 1];
      app.ui.pipes.node = createdNode ? createdNode.id : null;
      app.ui.pipes.run = null;
      setNodeDraft();
      app.ui.pipes.tab = 'config';
      syncParams(Object.assign({ p: next.id }, app.ui.pipes.node ? { node: app.ui.pipes.node } : {}));
      renderPipelineWorkspace($('#pipe-main'), next, epoch);
      loadPipelineList(epoch);
      toast('Added ' + KIND_META[kind].label + ' node', 'success', 'Pipeline updated');
    } catch (error) {
      toast(error.message || 'Could not add node', 'error', 'Add failed');
    }
  }

  async function runPipelineNow(epoch) {
    if (!guardCapability('run')) return;
    const pipeline = app.ui.pipes.pipeline;
    if (!pipeline || app.ui.pipes.runBusy) return;
    app.ui.pipes.runBusy = true;
    renderPipelineWorkspace($('#pipe-main'), pipeline, epoch);
    try {
      const raw = await api('POST', '/api/pipelines/' + encodeURIComponent(pipeline.id) + '/run');
      if (app.epoch !== epoch) return;
      const run = normalizeRun(raw);
      app.ui.pipes.run = run;
      app.ui.pipes.runBusy = false;
      pipeline.last_run = raw;
      renderPipelineWorkspace($('#pipe-main'), pipeline, epoch);
      loadPipelineList(epoch);
      refreshWorkspace(false);
      const failed = run.nodes.filter((n) => n.status === 'error');
      toast(
        run.status === 'ok' ? 'Pipeline completed · ' + fmtInt(run.nodes.reduce((s, n) => s + n.rows_out, 0)) + ' rows out'
          : 'Run failed' + (failed[0] ? ': ' + failed[0].error : ''),
        run.status === 'ok' ? 'success' : 'error',
        run.status === 'ok' ? 'Run succeeded' : 'Run failed'
      );
    } catch (error) {
      if (app.epoch !== epoch) return;
      app.ui.pipes.runBusy = false;
      renderPipelineWorkspace($('#pipe-main'), pipeline, epoch);
      toast(error.message || 'Could not run pipeline', 'error', 'Run failed');
    }
  }

  async function submitPipelinePlan(input, epoch) {
    if (!guardCapability('write')) return;
    const prompt = input.value.trim();
    if (!prompt) { input.focus(); toast('Describe the pipeline you want.', 'info', 'Add a prompt'); return; }
    if (app.ui.pipes.planBusy) return;
    app.ui.pipes.planBusy = true;
    const button = input.closest('.nl-bar').querySelector('.btn');
    if (button) button.dataset.loading = 'true';
    try {
      const raw = await api('POST', '/api/pipelines/plan', { prompt });
      if (app.epoch !== epoch) return;
      const created = normalizePipeline(raw);
      toast('Planned "' + created.name + '" · ' + created.nodes.length + ' nodes', 'success', 'Pipeline created');
      await loadPipelineList(epoch);
      app.ui.pipes.id = created.id;
      app.ui.pipes.node = null;
      input.value = '';
      syncParams({ p: created.id });
      const host = $('#pipe-main');
      if (host) {
        app.ui.pipes.pipeline = created;
        app.ui.pipes.run = created.last_run ? normalizeRun(created.last_run) : null;
        setNodeDraft();
        renderPipelineWorkspace(host, created, epoch);
        renderPipelineList($('#pipe-list'));
      }
      refreshWorkspace(false);
    } catch (error) {
      toast(error.message || 'Could not plan pipeline', 'error', 'Plan failed');
    } finally {
      app.ui.pipes.planBusy = false;
      if (button) button.dataset.loading = 'false';
    }
  }

  function openNewPipelineDialog(epoch) {
    if (!guardCapability('write')) return;
    const name = el('input', { className: 'input', placeholder: 'Revenue quality checks', value: '', 'aria-label': 'New pipeline name' });
    const description = el('textarea', { className: 'textarea', rows: '2', placeholder: 'What does this pipeline produce?', 'aria-label': 'New pipeline description' });
    const errorHost = el('div', {});
    const dialog = showDialog({
      title: 'New pipeline',
      subtitle: 'Start with an empty DAG. Nodes are added and edited individually.',
      body: el('div', { className: 'form-stack' },
        labeledField('Name', name),
        labeledField('Description', description, 'Optional. Shown on the canvas toolbar.'),
        errorHost
      ),
      actions: [
        { label: 'Cancel', className: 'btn-ghost', onClick: () => dialog.close() },
        {
          label: 'Create pipeline', className: 'btn-primary',
          onClick: async () => {
            if (!name.value.trim()) {
              clear(errorHost);
              errorHost.appendChild(el('div', { className: 'form-error' }, icon('alert'), el('span', { text: 'A pipeline needs a name.' })));
              name.focus();
              return;
            }
            const button = dialog.footer.querySelector('.btn-primary');
            if (button) button.dataset.loading = 'true';
            try {
              const raw = await api('POST', '/api/pipelines', { name: name.value.trim(), description: description.value.trim() });
              dialog.close();
              await refreshWorkspace(false);
              await loadPipelineList(epoch);
              const pipeline = normalizePipeline(raw);
              app.ui.pipes.id = pipeline.id;
              app.ui.pipes.node = null;
              app.ui.pipes.run = null;
              app.ui.pipes.pipeline = pipeline;
              syncParams({ p: pipeline.id });
              const host = $('#pipe-main');
              if (host) renderPipelineWorkspace(host, pipeline, epoch);
              renderPipelineList($('#pipe-list'));
              toast('Created pipeline ' + pipeline.name, 'success', 'Pipeline created');
            } catch (error) {
              clear(errorHost);
              errorHost.appendChild(el('div', { className: 'form-error' }, icon('alert'), el('span', { text: error.message || 'Could not create pipeline.' })));
              if (button) button.dataset.loading = 'false';
            }
          },
        },
      ],
    });
    setTimeout(() => name.focus(), 30);
  }

  /* ======================================================================
     Section 12 — Streams
     ====================================================================== */

  function renderStreamsView(main) {
    const view = el('div', { className: 'view view-fill' });
    view.appendChild(el('div', { className: 'view-head' },
      el('div', {},
        el('div', { className: 'view-title-row' }, el('h1', { className: 'view-title', text: 'Streams' }),
          el('span', { className: 'badge badge-green', text: 'WAL · Delta' })),
        el('div', { className: 'view-sub', text: 'Durable JSON ingestion with a write-ahead log and micro-batch commits into Delta. Events are acknowledged only after the WAL write.' })
      ),
      el('div', { className: 'view-actions' },
        gateButton(el('button', { className: 'btn btn-primary', type: 'button', onClick: () => openNewStreamDialog(app.epoch) }, icon('plus'), 'Create stream'), 'write', 'create streams'),
        el('button', { className: 'btn btn-ghost', type: 'button', onClick: () => loadStreamWorkspace(app.epoch, true) }, icon('refresh'), 'Refresh')
      )
    ));
    const streamsReadOnly = readOnlyBanner('write');
    if (streamsReadOnly) view.appendChild(streamsReadOnly);
    const layout = el('div', { className: 'stream-layout', id: 'stream-layout' },
      el('div', { className: 'stream-cards', id: 'stream-cards' }, makeSkeleton(2, 'stream-card')),
      el('div', { className: 'stream-detail', id: 'stream-detail' }, makeSkeleton(6))
    );
    view.appendChild(layout);
    main.appendChild(view);
    loadStreamWorkspace(app.epoch);
  }

  async function loadStreamWorkspace(epoch, manual) {
    if (app.epoch !== epoch) return;
    const cardsHost = $('#stream-cards');
    const detailHost = $('#stream-detail');
    if (!cardsHost || !detailHost) return;
    try {
      const list = (await api('GET', '/api/streams')) || [];
      if (app.epoch !== epoch) return;
      app.ui.streams.list = list.map(normalizeStream).filter(Boolean);
      let name = app.params.s || app.ui.streams.name || (app.ui.streams.list[0] && app.ui.streams.list[0].spec.name);
      if (!name || !app.ui.streams.list.some((s) => s.spec.name === name)) name = app.ui.streams.list[0] ? app.ui.streams.list[0].spec.name : null;
      app.ui.streams.name = name;
      if (!name) {
        renderStreamsEmpty(cardsHost, detailHost);
        return;
      }
      syncParams({ s: name });
      const selected = app.ui.streams.list.find((s) => s.spec.name === name);
      if (app.ui.streams.status && app.ui.streams.status.spec.name !== name) {
        app.ui.streams.events = [];
        app.ui.streams.seq = 0;
      }
      app.ui.streams.status = selected || app.ui.streams.status;
      renderStreamCards(cardsHost);
      renderStreamDetail(detailHost, epoch);
      if (manual) toast('Streams refreshed', 'success', 'Up to date');
      pollStreamOnce(epoch);
      scheduleStreamPoll(epoch, 1000);
    } catch (error) {
      if (app.epoch !== epoch) return;
      clear(cardsHost);
      clear(detailHost);
      detailHost.appendChild(emptyState('alert', 'Could not load streams', error.message || String(error),
        el('button', { className: 'btn', type: 'button', onClick: () => loadStreamWorkspace(epoch) }, icon('refresh'), 'Retry')));
    }
  }

  function renderStreamsEmpty(cardsHost, detailHost) {
    clear(cardsHost);
    cardsHost.appendChild(el('button', {
      className: 'stream-add-card', type: 'button', style: { minHeight: '72px' },
      onClick: () => openNewStreamDialog(app.epoch),
    }, icon('plus'), 'Create a stream'));
    clear(detailHost);
    detailHost.style.gridTemplateColumns = '1fr';
    detailHost.appendChild(el('div', { className: 'panel', style: { padding: '10px' } },
      emptyState('stream', 'No streams yet',
        'A stream writes each event to a WAL before acknowledging it, then commits micro-batches into a Delta table. Create one to get a live tail and pending/committed counters.',
        el('button', { className: 'btn btn-primary', type: 'button', onClick: () => openNewStreamDialog(app.epoch) }, icon('plus'), 'Create your first stream'))
    ));
  }

  function renderStreamCards(host) {
    const list = app.ui.streams.list || [];
    clear(host);
    for (const stream of list) {
      const status = app.ui.streams.status && app.ui.streams.status.spec.name === stream.spec.name ? app.ui.streams.status : stream;
      const active = stream.spec.name === app.ui.streams.name;
      const card = el('button', {
        className: 'stream-card' + (active ? ' active' : ''),
        type: 'button', 'aria-current': active ? 'true' : null,
        onClick: () => selectStream(stream.spec.name, app.epoch),
      },
        el('span', { className: 'stream-card-top' },
          icon('stream'),
          el('span', { className: 'stream-card-name', text: stream.spec.name }),
          status.last_error ? el('span', { className: 'chip chip-red', text: 'error' }) : el('span', { className: 'live-pill' }, el('span', { className: 'live-dot' }), 'live')
        ),
        el('span', { className: 'stream-card-target', text: stream.spec.database + '.' + stream.spec.table }),
        el('span', { className: 'stream-card-stats', dataset: { cardName: stream.spec.name } },
          el('span', { className: 'chip chip-amber', dataset: { streamPending: '1' }, text: (status.pending || 0) + ' pending' }),
          el('span', { className: 'chip chip-green', dataset: { streamCommitted: '1' }, text: fmtCompact(status.committed_events) + ' committed' }),
          el('span', { className: 'chip chip-mono', text: 'v' + status.target_version })
        )
      );
      host.appendChild(card);
    }
    host.appendChild(el('button', {
      className: 'stream-add-card', type: 'button',
      onClick: () => openNewStreamDialog(app.epoch),
    }, icon('plus'), 'New stream'));
  }

  function selectStream(name, epoch) {
    if (app.epoch !== epoch) return;
    stopStreamPolling();
    app.ui.streams.name = name;
    app.ui.streams.events = [];
    app.ui.streams.seq = 0;
    app.ui.streams.newSeqs = new Set();
    app.ui.streams.paused = false;
    const status = app.ui.streams.list.find((s) => s.spec.name === name);
    app.ui.streams.status = status || null;
    syncParams({ s: name });
    const cards = $('#stream-cards');
    const detail = $('#stream-detail');
    if (cards) renderStreamCards(cards);
    if (detail) renderStreamDetail(detail, epoch);
    pollStreamOnce(epoch);
    scheduleStreamPoll(epoch, 1000);
  }

  function renderStreamDetail(host, epoch) {
    const status = app.ui.streams.status;
    if (!status) {
      clear(host);
      host.style.gridTemplateColumns = '1fr';
      host.appendChild(el('div', { className: 'panel' }, emptyState('stream', 'Select a stream', 'Pick a stream above to open its live tail.')));
      return;
    }
    host.style.gridTemplateColumns = '';
    clear(host);
    const paused = app.ui.streams.paused;
    const main = el('div', { className: 'panel stream-main' });
    const head = el('div', { className: 'stream-head' },
      el('div', {},
        el('div', { className: 'stream-title' }, icon('stream'), el('span', { text: status.spec.name }),
          el('span', { className: 'live-pill', id: 'stream-live-pill' }, el('span', { className: 'live-dot' }), paused ? 'paused' : 'live')
        ),
        el('div', { className: 'stream-target', text: status.spec.database + '.' + status.spec.table + ' · flush every ' + status.spec.flush_interval_ms + ' ms · batch ≤ ' + status.spec.max_batch })
      ),
      el('div', { className: 'stream-actions' },
        gateButton(el('button', {
          className: 'btn btn-sm', type: 'button',
          onClick: (event) => sendStreamEvents(1, event.currentTarget, epoch),
        }, icon('send'), 'Send test event'), 'run', 'send stream events'),
        gateButton(el('button', {
          className: 'btn btn-sm', type: 'button',
          onClick: (event) => sendStreamEvents(5, event.currentTarget, epoch),
        }, icon('plus'), 'Burst +5'), 'run', 'send stream events'),
        gateButton(el('button', {
          className: 'btn btn-sm btn-primary', type: 'button',
          onClick: (event) => flushStream(event.currentTarget, epoch),
        }, icon('sink'), 'Flush'), 'run', 'flush streams'),
        el('button', {
          className: 'btn btn-sm btn-ghost', type: 'button',
          onClick: (event) => {
            app.ui.streams.paused = !app.ui.streams.paused;
            event.currentTarget.textContent = app.ui.streams.paused ? 'Resume' : 'Pause';
            const pill = $('#stream-live-pill');
            if (pill) { pill.lastChild.textContent = app.ui.streams.paused ? 'paused' : 'live'; }
            if (app.ui.streams.paused) stopStreamPolling();
            else { pollStreamOnce(epoch); scheduleStreamPoll(epoch, 1000); }
          },
        }, paused ? 'Resume' : 'Pause'),
        gateButton(el('button', {
          className: 'icon-btn', type: 'button', 'aria-label': 'Delete stream', title: 'Delete stream',
          onClick: () => deleteStream(status, epoch),
        }, icon('trash')), 'write', 'delete streams')
      )
    );
    main.appendChild(head);

    if (status.last_error) {
      main.appendChild(el('div', { className: 'run-banner error' }, icon('alert'),
        el('span', { className: 'run-title', text: 'Last flush failed' }),
        el('span', { className: 'run-meta', text: status.last_error })));
    }

    const tailScroll = el('div', { className: 'tail-scroll', id: 'stream-tail' });
    main.appendChild(tailScroll);
    const foot = el('div', { className: 'tail-foot', id: 'stream-tail-foot' });
    main.appendChild(foot);
    renderStreamTail(tailScroll, foot);
    host.appendChild(main);

    const side = el('div', { className: 'stream-side' });
    const stats = el('div', { className: 'stream-stat-grid' },
      streamStat('Pending', status.pending, 'pending', 'WAL events'),
      streamStat('Committed', fmtCompact(status.committed_events), 'committed', 'in Delta'),
      streamStat('Total events', fmtCompact(status.total_events), '', 'since creation'),
      streamStat('Target version', 'v' + status.target_version, 'version', status.spec.database + '.' + status.spec.table)
    );
    side.appendChild(stats);
    const sparkCard = el('div', { className: 'panel spark-card' },
      el('div', { className: 'spark-head' },
        el('span', { className: 'spark-title', text: 'Events / second' }),
        el('span', { className: 'spark-value', id: 'stream-spark-value', text: '0 in 30s' })
      ),
      svgEl('svg', { class: 'sparkline', id: 'stream-sparkline', viewBox: '0 0 230 58', role: 'img', 'aria-label': 'Event counts by second, last 30 seconds' })
    );
    side.appendChild(sparkCard);
    side.appendChild(el('div', { className: 'panel' },
      panelTitle('columns', 'Event schema', el('span', { className: 'field-hint', text: schemaColumns(status.spec.schema).length + ' fields' })),
      el('div', { className: 'panel-body' }, schemaStrip(status.spec.schema))
    ));
    side.appendChild(el('div', { className: 'panel' },
      panelTitle('clock', 'WAL / commit', null),
      el('div', { className: 'panel-body form-stack' },
        el('div', { className: 'run-node-list' },
          el('div', { className: 'run-node-row' }, el('span', { className: 'rn-name', text: 'flush interval' }), el('span', { className: 'rn-stats', text: status.spec.flush_interval_ms + ' ms' })),
          el('div', { className: 'run-node-row' }, el('span', { className: 'rn-name', text: 'max batch' }), el('span', { className: 'rn-stats', text: String(status.spec.max_batch) })),
          el('div', { className: 'run-node-row' }, el('span', { className: 'rn-name', text: 'last flush' }), el('span', { className: 'rn-stats', id: 'stream-last-flush', text: status.last_flush_at ? relTime(status.last_flush_at) : 'never' }))
        ),
        el('div', { className: 'field-hint', text: 'Acknowledged only after wal.jsonl is durable. Commits append to _delta_log.' })
      )
    ));
    host.appendChild(side);
    updateStreamSparkline();
    updateStreamTailFoot();
  }

  function streamStat(label, value, cls, note) {
    return el('div', { className: 'stream-stat' },
      el('span', { className: 's-label', text: label }),
      el('div', { className: 's-value ' + (cls || ''), dataset: { streamStat: label.toLowerCase().replace(/\s+/g, '-') }, text: String(value) }),
      el('span', { className: 's-note', text: note })
    );
  }

  function streamColumns() {
    const status = app.ui.streams.status;
    const cols = status ? schemaColumns(status.spec.schema).map((c) => c.name) : [];
    const seen = new Set(cols.map((c) => c.toLowerCase()));
    for (const row of app.ui.streams.events.slice(0, 40)) {
      for (const key of Object.keys(row.event || {})) {
        if (!seen.has(key.toLowerCase())) { seen.add(key.toLowerCase()); cols.push(key); }
      }
    }
    return cols;
  }

  function renderStreamTail(host, foot) {
    const columns = streamColumns();
    const events = app.ui.streams.events;
    clear(host);
    if (!events.length) {
      host.appendChild(el('div', { className: 'tail-empty', text: 'Waiting for events. Send a test event or a burst of five.' }));
    } else {
      const table = el('table', { className: 'tail-table' });
      const thead = el('thead');
      const tr = el('tr');
      tr.appendChild(el('th', { scope: 'col', text: 'seq' }));
      tr.appendChild(el('th', { scope: 'col', text: 'received' }));
      for (const col of columns) tr.appendChild(el('th', { scope: 'col', text: col }));
      thead.appendChild(tr);
      const tbody = el('tbody', { id: 'stream-tail-body' });
      events.forEach((row) => {
        const line = el('tr', { className: app.ui.streams.newSeqs.has(row.seq) ? 'new' : '' });
        line.appendChild(el('td', { className: 't-seq', text: String(row.seq) }));
        line.appendChild(el('td', { className: 't-time', text: fmtTime(row.at) }));
        for (const col of columns) {
          const value = row.event ? row.event[col] : null;
          const text = value == null ? 'null' : (typeof value === 'object' ? jsonPreview(value, 120) : String(value));
          line.appendChild(el('td', { title: text, text }));
        }
        tbody.appendChild(line);
      });
      table.append(thead, tbody);
      host.appendChild(table);
    }
    const status = app.ui.streams.status;
    if (foot) {
      clear(foot);
      foot.append(
        el('span', { className: 'live-pill' }, el('span', { className: 'live-dot' }), app.ui.streams.paused ? 'paused' : 'polling every 1s'),
        el('span', { className: 'field-hint', text: '· after seq ' + fmtInt(app.ui.streams.seq) }),
        el('span', { className: 'toolbar-spacer' }),
        el('span', { className: 'field-hint', id: 'stream-tail-note', text: events.length + ' ' + plural(events.length, 'event') + ' in buffer' })
      );
    }
    app.ui.streams.newSeqs = new Set();
  }

  function updateStreamTailFoot() {
    const foot = $('#stream-tail-foot');
    if (foot) {
      const note = $('#stream-tail-note', foot);
      if (note) note.textContent = app.ui.streams.events.length + ' ' + plural(app.ui.streams.events.length, 'event') + ' in buffer';
    }
  }

  function updateStreamSparkline() {
    const svg = $('#stream-sparkline');
    const valueLabel = $('#stream-spark-value');
    if (!svg) return;
    clear(svg);
    const counts = new Array(30).fill(0);
    const now = Date.now();
    for (const row of app.ui.streams.events) {
      const age = now - toMs(row.at);
      if (age >= 0 && age < 30000) {
        const idx = 29 - Math.floor(age / 1000);
        if (idx >= 0 && idx < 30) counts[idx]++;
      }
    }
    const total = counts.reduce((a, b) => a + b, 0);
    if (valueLabel) valueLabel.textContent = total + ' in 30s';
    const path = sparklinePath(counts, 230, 50, 4);
    for (let i = 1; i < 4; i++) {
      svg.appendChild(svgEl('line', { class: 'spark-grid', x1: '2', y1: String(12 * i), x2: '228', y2: String(12 * i) }));
    }
    svg.appendChild(svgEl('path', { class: 'spark-area', d: path.area }));
    svg.appendChild(svgEl('path', { class: 'spark-line', d: path.line }));
    svg.appendChild(svgEl('text', { class: 'spark-axis', x: '2', y: '56', text: '-30s' }));
    svg.appendChild(svgEl('text', { class: 'spark-axis', x: '228', y: '56', 'text-anchor': 'end', text: 'now' }));
  }

  async function pollStreamOnce(epoch) {
    if (app.epoch !== epoch) return;
    const name = app.ui.streams.name;
    if (!name) return;
    try {
      const after = app.ui.streams.seq || 0;
      const res = await api('GET', '/api/streams/' + encodeURIComponent(name) + '/events?after=' + after);
      if (app.epoch !== epoch || app.ui.streams.name !== name) return;
      const incoming = (res.events || []).map((e) => ({
        seq: Number(e.seq) || 0,
        at: e.at || Date.now(),
        event: e.event && typeof e.event === 'object' ? e.event : {},
      })).filter((e) => e.seq > 0 && e.seq > after);
      if (incoming.length) {
        const maxSeq = incoming.reduce((max, e) => Math.max(max, e.seq), after);
        if (after === 0) {
          app.ui.streams.events = incoming.slice().sort((a, b) => b.seq - a.seq);
        } else {
          const fresh = incoming.sort((a, b) => b.seq - a.seq);
          for (const row of fresh) app.ui.streams.newSeqs.add(row.seq);
          app.ui.streams.events = fresh.concat(app.ui.streams.events).slice(0, 140);
        }
        app.ui.streams.seq = maxSeq;
        const tail = $('#stream-tail');
        const foot = $('#stream-tail-foot');
        if (tail) renderStreamTail(tail, foot);
        updateStreamSparkline();
      }
      if (res.status) applyStreamStatus(res.status);
    } catch (error) {
      if (app.epoch !== epoch) return;
      const foot = $('#stream-tail-foot');
      if (foot) foot.appendChild(el('span', { className: 'field-hint', style: { color: 'var(--red)' }, text: '· poll failed' }));
      app.ui.streams.lastPollError = error.message || String(error);
    }
  }

  function scheduleStreamPoll(epoch, delay) {
    stopStreamPolling();
    if (app.ui.streams.paused) return;
    app.ui.streams.timer = setTimeout(async () => {
      if (app.epoch !== epoch || app.view !== 'streams') return;
      await pollStreamOnce(epoch);
      if (app.epoch === epoch && app.view === 'streams' && !app.ui.streams.paused) scheduleStreamPoll(epoch, 1000);
    }, delay == null ? 1000 : delay);
    app.viewCleanup = stopStreamPolling;
  }

  function stopStreamPolling() {
    if (app.ui.streams.timer) clearTimeout(app.ui.streams.timer);
    app.ui.streams.timer = null;
  }

  function applyStreamStatus(rawStatus) {
    if (!rawStatus) return;
    const status = normalizeStream(rawStatus);
    if (!status) return;
    app.ui.streams.status = status;
    const idx = app.ui.streams.list.findIndex((s) => s.spec.name === status.spec.name);
    if (idx >= 0) app.ui.streams.list[idx] = status;
    const values = {
      pending: String(status.pending),
      committed: fmtCompact(status.committed_events),
      'total-events': fmtCompact(status.total_events),
      'target-version': 'v' + status.target_version,
    };
    for (const [key, value] of Object.entries(values)) {
      const node = $('[data-stream-stat="' + key + '"]');
      if (node) node.textContent = value;
    }
    const card = $('[data-card-name="' + status.spec.name + '"]');
    if (card) {
      const pending = $('[data-stream-pending]', card);
      const committed = $('[data-stream-committed]', card);
      if (pending) pending.textContent = status.pending + ' pending';
      if (committed) committed.textContent = fmtCompact(status.committed_events) + ' committed';
    }
    const lastFlush = $('#stream-last-flush');
    if (lastFlush) lastFlush.textContent = status.last_flush_at ? relTime(status.last_flush_at) : 'never';
    const tailFoot = $('#stream-tail-foot');
    if (tailFoot) updateStreamTailFoot();
  }

  function makeStreamEvent(schema) {
    const columns = schemaColumns(schema);
    const event = {};
    for (const col of columns) {
      if (col.name.toLowerCase() === 'event_time' || col.name.toLowerCase() === 'timestamp' || col.name.toLowerCase().endsWith('_at')) {
        event[col.name] = new Date().toISOString();
      } else {
        event[col.name] = sampleValueFor(col);
      }
    }
    return event;
  }

  async function sendStreamEvents(count, button, epoch) {
    if (!guardCapability('run')) return;
    const status = app.ui.streams.status;
    if (!status) return;
    if (button) button.dataset.loading = 'true';
    try {
      const events = Array.from({ length: count }, () => makeStreamEvent(status.spec.schema));
      const result = await api('POST', '/api/streams/' + encodeURIComponent(status.spec.name) + '/events', { events });
      if (app.epoch !== epoch) return;
      toast('Accepted ' + (result.accepted || count) + ' event' + (count > 1 ? 's' : '') + ' into the WAL', 'success', 'Stream write acknowledged');
      await pollStreamOnce(epoch);
    } catch (error) {
      toast(error.message || 'Could not push events', 'error', 'Stream write failed');
    } finally {
      if (button) button.dataset.loading = 'false';
    }
  }

  async function flushStream(button, epoch) {
    if (!guardCapability('run')) return;
    const status = app.ui.streams.status;
    if (!status) return;
    if (button) button.dataset.loading = 'true';
    try {
      const result = await api('POST', '/api/streams/' + encodeURIComponent(status.spec.name) + '/flush');
      if (app.epoch !== epoch) return;
      toast('Committed ' + (result.rows != null ? result.rows : status.pending) + ' ' + plural(result.rows != null ? result.rows : status.pending, 'event') + ' · target v' + (result.version != null ? result.version : status.target_version + 1), 'success', 'Delta commit');
      const rawList = await api('GET', '/api/streams');
      if (app.epoch !== epoch) return;
      app.ui.streams.list = (rawList || []).map(normalizeStream).filter(Boolean);
      const updated = app.ui.streams.list.find((s) => s.spec.name === status.spec.name);
      if (updated) applyStreamStatus(updated);
      const cards = $('#stream-cards');
      if (cards) renderStreamCards(cards);
      await pollStreamOnce(epoch);
      refreshWorkspace(false);
    } catch (error) {
      toast(error.message || 'Flush failed', 'error', 'Flush failed');
    } finally {
      if (button) button.dataset.loading = 'false';
    }
  }

  async function deleteStream(status, epoch) {
    if (!guardCapability('write')) return;
    const ok = await confirmAction({
      title: 'Delete stream "' + status.spec.name + '"?',
      message: 'The stream spec and WAL are removed.',
      detail: 'Already committed rows stay in ' + status.spec.database + '.' + status.spec.table + '. Pending WAL events are discarded.',
      confirmLabel: 'Delete stream',
    });
    if (!ok) return;
    try {
      await api('DELETE', '/api/streams/' + encodeURIComponent(status.spec.name));
      toast('Deleted stream ' + status.spec.name, 'success', 'Stream removed');
      app.ui.streams.name = null;
      app.ui.streams.events = [];
      app.ui.streams.seq = 0;
      syncParams({});
      await refreshWorkspace(false);
      if (app.epoch === epoch) reloadCurrentView();
    } catch (error) {
      toast(error.message || 'Could not delete stream', 'error', 'Delete failed');
    }
  }

  function openNewStreamDialog(epoch) {
    if (!guardCapability('write')) return;
    const state = app.state || { lake: { databases: ['sales'] } };
    const dbListId = 'stream-db-' + uid('dl');
    const defaultDb = (app.ui.streams.status && app.ui.streams.status.spec.database)
      || app.ui.lake.db
      || (state.lake.databases.includes('sales') ? 'sales' : (state.lake.databases[0] || 'sales'));
    const name = el('input', { className: 'input mono', placeholder: 'orders_live', 'aria-label': 'Stream name' });
    const database = el('input', { className: 'input mono', list: dbListId, value: defaultDb, 'aria-label': 'Stream target database' });
    const table = el('input', { className: 'input mono', placeholder: 'orders_live', 'aria-label': 'Stream target table' });
    const flush = el('input', { className: 'input mono', type: 'number', min: '100', value: '750', 'aria-label': 'Flush interval in milliseconds' });
    const batch = el('input', { className: 'input mono', type: 'number', min: '1', value: '500', 'aria-label': 'Maximum events per batch' });
    const errorHost = el('div', {});
    let schemaRows = [
      { name: 'order_id', type: 'string' },
      { name: 'region', type: 'string' },
      { name: 'quantity', type: 'long' },
      { name: 'total', type: 'double' },
      { name: 'event_time', type: 'timestamp' },
    ];
    const types = ['string', 'long', 'double', 'boolean', 'date', 'timestamp', 'json'];
    const schemaHost = el('div', { className: 'column-editor' });
    const renderSchema = () => {
      clear(schemaHost);
      schemaHost.appendChild(el('div', { className: 'column-head' }, el('span', { text: 'Field' }), el('span', { text: 'Type' }), el('span', {}), el('span', {})));
      schemaRows.forEach((col, index) => {
        schemaHost.appendChild(el('div', { className: 'column-row' },
          el('input', {
            className: 'input mono', value: col.name, placeholder: 'field_name',
            'aria-label': 'Event field ' + (index + 1) + ' name',
            onInput: (event) => { schemaRows[index].name = event.target.value; },
          }),
          el('select', {
            className: 'select', 'aria-label': 'Event field ' + (index + 1) + ' type',
            onChange: (event) => { schemaRows[index].type = event.target.value; },
          }, types.map((t) => el('option', { value: t, selected: t === col.type, text: t }))),
          el('span', {}),
          el('button', {
            className: 'icon-btn', type: 'button', 'aria-label': 'Remove field', disabled: schemaRows.length <= 1,
            onClick: () => { schemaRows.splice(index, 1); renderSchema(); },
          }, icon('trash'))
        ));
      });
      schemaHost.appendChild(el('button', {
        className: 'btn btn-sm btn-ghost repeater-add', type: 'button',
        onClick: () => { schemaRows.push({ name: '', type: 'string' }); renderSchema(); },
      }, icon('plus'), 'Add field'));
    };
    renderSchema();

    const body = el('div', { className: 'form-stack' },
      el('div', { className: 'form-grid' },
        labeledField('Stream name', name),
        labeledField('Database', el('div', {},
          database,
          el('datalist', { id: dbListId }, (state.lake.databases || []).map((db) => el('option', { value: db })))
        )),
        labeledField('Target table', table, 'Created automatically with _ingest_ts and _stream.'),
        labeledField('Flush interval (ms)', flush, 'Default 750. Micro-batch window.'),
        labeledField('Max batch', batch, 'Maximum events per Delta commit.'),
        el('div', {})
      ),
      labeledField('Event schema', schemaHost, 'Metadata columns _ingest_ts and _stream are added to the target table automatically.'),
      errorHost
    );
    const dialog = showDialog({
      title: 'Create stream',
      subtitle: 'Durable JSON ingestion. Events land in a WAL first, then commit to Delta in micro-batches.',
      body,
      note: 'Target table stored under <root>/warehouse',
      actions: [
        { label: 'Cancel', className: 'btn-ghost', onClick: () => dialog.close() },
        {
          label: 'Create stream', className: 'btn-primary',
          onClick: async () => {
            const errors = [];
            if (!name.value.trim()) errors.push('a stream name');
            if (!database.value.trim()) errors.push('a database');
            if (!schemaRows.filter((r) => r.name.trim()).length) errors.push('at least one event field');
            clear(errorHost);
            if (errors.length) {
              errorHost.appendChild(el('div', { className: 'form-error' }, icon('alert'), el('span', { text: 'Provide ' + errors.join(', ') + '.' })));
              return;
            }
            const button = dialog.footer.querySelector('.btn-primary');
            if (button) button.dataset.loading = 'true';
            try {
              const streamName = name.value.trim();
              await api('POST', '/api/streams', {
                name: streamName,
                database: database.value.trim(),
                table: table.value.trim() || streamName,
                schema: { columns: schemaRows.filter((r) => r.name.trim()).map((r) => ({ name: r.name.trim(), type: r.type, data_type: r.type, nullable: true })) },
                flush_interval_ms: Number(flush.value) || 750,
                max_batch: Number(batch.value) || 500,
              });
              dialog.close();
              toast('Created stream ' + streamName, 'success', 'Stream ready');
              app.ui.streams.name = streamName;
              app.ui.streams.events = [];
              syncParams({ s: streamName });
              await refreshWorkspace(false);
              if (app.epoch !== epoch) return;
              reloadCurrentView();
            } catch (error) {
              clear(errorHost);
              errorHost.appendChild(el('div', { className: 'form-error' }, icon('alert'), el('span', { text: error.message || 'Could not create stream.' })));
              if (button) button.dataset.loading = 'false';
            }
          },
        },
      ],
    });
    setTimeout(() => name.focus(), 30);
  }

  /* ======================================================================
     Section 13 — Reports
     ====================================================================== */

  function renderReportsView(main) {
    const view = el('div', { className: 'view view-fill' });
    view.appendChild(el('div', { className: 'view-head' },
      el('div', {},
        el('div', { className: 'view-title-row' }, el('h1', { className: 'view-title', text: 'Reports' }),
          el('span', { className: 'badge badge-amber', text: 'Power BI model' })),
        el('div', { className: 'view-sub', text: 'The Contoso Sales report rendered to SVG by the same graphcraft-core engine the desktop app and agent use. Page tabs, visuals and the model are shared.' })
      ),
      el('div', { className: 'view-actions' },
        el('button', { className: 'btn btn-ghost', type: 'button', onClick: () => loadReport(app.epoch, true) }, icon('refresh'), 'Refresh')
      )
    ));
    const layout = el('div', { className: 'reports-layout' },
      el('div', { className: 'report-main', id: 'report-main' }, makeSkeleton(6)),
      el('div', { className: 'panel report-side', id: 'report-side' }, makeSkeleton(4))
    );
    view.appendChild(layout);
    main.appendChild(view);
    loadReport(app.epoch, false);
  }

  async function loadReport(epoch, manual) {
    try {
      const report = normalizeReport(await api('GET', '/api/report'));
      if (app.epoch !== epoch) return;
      app.ui.reports.report = report;
      const paramPage = app.params.page != null ? Number(app.params.page) : null;
      const activeIndex = report.pages.findIndex((p) => p.active);
      let page;
      if (paramPage != null && Number.isFinite(paramPage)) page = paramPage;
      else if (app.ui.reports.loaded) page = app.ui.reports.page || 0;
      else page = activeIndex >= 0 ? activeIndex : 0;
      app.ui.reports.loaded = true;
      if (!report.pages.length) page = 0;
      page = Math.max(0, Math.min(report.pages.length - 1, page));
      app.ui.reports.page = page;
      syncParams({ page: String(page) });
      renderReportSurface(epoch);
      if (manual) toast('Report refreshed', 'success', 'SVG reloaded');
    } catch (error) {
      if (app.epoch !== epoch) return;
      const reportMain = $('#report-main');
      const side = $('#report-side');
      if (reportMain) {
        clear(reportMain);
        reportMain.appendChild(el('div', { className: 'panel', style: { padding: '20px' } },
          emptyState('alert', 'Could not load report', error.message || String(error),
            el('button', { className: 'btn', type: 'button', onClick: () => loadReport(epoch, false) }, icon('refresh'), 'Retry'))
        ));
      }
      if (side) clear(side);
    }
  }

  function renderReportSurface(epoch) {
    const report = app.ui.reports.report;
    const main = $('#report-main');
    const side = $('#report-side');
    if (!report || !main || !side) return;
    if (!report.pages.length) {
      clear(main);
      main.appendChild(el('div', { className: 'panel', style: { padding: '16px' } },
        emptyState('report', 'No report pages', 'Seed the workspace or create a visual through the agent to render a report page.')));
      clear(side);
      return;
    }
    const page = app.ui.reports.page;
    renderReportMain(main, report, page, epoch);
    renderReportSide(side, report, page, epoch);
  }

  function reportImageSrc(page) {
    if (API.mode === 'mock') return mockReportDataUrl(page);
    return '/api/report.svg?page=' + encodeURIComponent(page) + '&t=' + Date.now();
  }

  function mockReportDataUrl(page) {
    return 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(mockReportSvg(page));
  }

  function renderReportMain(host, report, page, epoch) {
    clear(host);
    const tabs = tabset(
      report.pages.map((p, i) => ({ key: String(i), label: p.name, count: p.visuals.length })),
      String(page),
      (key) => selectReportPage(Number(key), epoch)
    );
    const pageData = report.pages[page];
    host.appendChild(el('div', { className: 'report-tabs-row' },
      tabs,
      el('span', { className: 'toolbar-spacer' }),
      el('span', { className: 'chip chip-mono', text: 'page ' + (page + 1) + ' / ' + report.pages.length })
    ));

    const frame = el('div', { className: 'report-frame' });
    const canvas = el('div', { className: 'report-canvas' });
    const loading = el('div', { className: 'report-loading' },
      el('div', { className: 'report-loading-inner' }, el('span', { className: 'spinner lg' }), el('span', { text: 'Rendering SVG from graphcraft-core…' }))
    );
    const img = el('img', {
      src: reportImageSrc(page),
      alt: report.name + ' — ' + (pageData ? pageData.name : 'report page'),
      draggable: 'false',
    });
    img.addEventListener('load', () => loading.remove());
    img.addEventListener('error', () => {
      if (API.mode === 'server') {
        img.src = mockReportDataUrl(page);
        toast('Report SVG endpoint was unavailable — showing the mock render.', 'info', 'Report fallback');
      } else {
        loading.remove();
        canvas.appendChild(el('div', { className: 'report-error' }, 'Could not render this report page.'));
      }
    });
    canvas.append(img, loading);
    frame.appendChild(canvas);
    host.appendChild(frame);
    host.appendChild(el('div', { className: 'report-note' },
      icon('agent'),
      el('div', {},
        el('strong', { text: 'Same model as the desktop app. ' }),
        'This SVG is produced by graphcraft-core from ' + report.name + ' — the agent gets PNG renders of the same visuals, and changes made through tools appear here.'
      )
    ));
  }

  function renderReportSide(host, report, page, epoch) {
    clear(host);
    const pageData = report.pages[page] || { visuals: [] };
    host.appendChild(el('div', { className: 'panel-head' },
      el('div', { className: 'panel-title' }, icon('report'), el('span', { text: 'Visuals' })),
      el('span', { className: 'field-hint', text: pageData.visuals.length + ' on page' })
    ));
    const list = el('div', { className: 'visual-list' });
    if (!pageData.visuals.length) {
      list.appendChild(emptyState('report', 'No visuals', 'This page has no visuals yet. Ask the agent to add one.'));
    }
    for (const visual of pageData.visuals) {
      list.appendChild(el('div', { className: 'visual-row' },
        icon(visualIcon(visual.kind)),
        el('div', { className: 'visual-copy' },
          el('span', { className: 'visual-title', text: visual.title, title: visual.title }),
          el('span', { className: 'visual-kind', text: visual.kind })
        ),
        el('button', {
          className: 'btn btn-sm btn-ghost', type: 'button',
          'aria-label': 'Render visual ' + visual.title,
          onClick: () => openVisualDialog(report, visual),
        }, 'Render')
      ));
    }
    host.appendChild(list);
    host.appendChild(el('div', { className: 'report-side-foot' },
      icon('shield'), 'graphcraft-core · offline SVG'
    ));
  }

  function visualIcon(kind) {
    const k = String(kind || '').toLowerCase();
    if (k.includes('table') || k.includes('matrix')) return 'table';
    if (k.includes('slicer')) return 'filter';
    if (k.includes('map')) return 'globe';
    return 'report';
  }

  function selectReportPage(page, epoch) {
    if (app.epoch !== epoch) return;
    const report = app.ui.reports.report;
    if (!report) return;
    const clamped = Math.max(0, Math.min(report.pages.length - 1, page));
    app.ui.reports.page = clamped;
    syncParams({ page: String(clamped) });
    renderReportSurface(epoch);
  }

  function visualImageSrc(visual) {
    if (API.mode === 'mock') return 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(mockVisualSvg(visual));
    return '/api/report/visual/' + encodeURIComponent(visual.id) + '.svg?t=' + Date.now();
  }
  function openVisualDialog(report, visual) {
    const body = el('div', { className: 'form-stack' },
      el('img', { className: 'image-preview', src: visualImageSrc(visual), alt: visual.title + ' (' + visual.kind + ')' }),
      el('div', { className: 'report-note' }, icon('agent'),
        'Rendered from ' + report.name + ' · visual ' + visual.id + ' · the same model the agent can inspect and modify through graphcraft_* tools.')
    );
    const dialog = showDialog({
      title: visual.title,
      subtitle: visual.kind + ' · ' + report.name,
      wide: true,
      body,
      actions: [{ label: 'Close', className: 'btn-primary', onClick: () => dialog.close() }],
    });
    const img = $('img', body);
    if (img) {
      img.addEventListener('error', () => {
        if (API.mode === 'server') {
          img.src = 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(mockVisualSvg(visual));
        } else {
          img.replaceWith(el('div', { className: 'report-error' }, 'Could not render this visual.'));
        }
      }, { once: true });
    }
  }

  /* ======================================================================
     Section 14 — Agent configuration and chat
     ====================================================================== */

  function renderAgentView(main) {
    const view = el('div', { className: 'view view-fill' });
    view.appendChild(el('div', { className: 'view-head' },
      el('div', {},
        el('div', { className: 'view-title-row' }, el('h1', { className: 'view-title', text: 'Agent' }),
          el('span', { className: 'badge badge-2', text: 'Bring your own model' })),
        el('div', { className: 'view-sub', text: 'Point Studio at any OpenAI-compatible endpoint, Anthropic or Gemini. Keys are written only to the local secrets file and masked by the API.' })
      ),
      el('div', { className: 'view-actions' },
        el('button', { className: 'btn btn-ghost', type: 'button', onClick: () => setAgentOpen(true, true) }, icon('panel'), 'Open assistant panel')
      )
    ));

    const agentReadOnly = readOnlyBanner('agent');
    if (agentReadOnly) view.appendChild(agentReadOnly);

    const configPanel = el('div', { className: 'panel agent-config-panel', id: 'agent-config' }, makeSkeleton(8));
    const chatPanel = el('div', { className: 'panel agent-chat-panel', id: 'agent-chat' });
    chatPanel.appendChild(el('div', { className: 'chat-head' },
      el('div', { className: 'panel-title' }, icon('agent'), el('span', { text: 'Conversation' })),
      el('div', { className: 'toolbar' },
        el('span', { className: 'chip chip-mono', id: 'agent-chat-provider', text: 'no provider' }),
        el('button', { className: 'btn btn-sm btn-ghost', type: 'button', onClick: clearChat }, icon('refresh'), 'New')
      )
    ));
    const chatBody = el('div', { id: 'agent-chat-body', style: { display: 'flex', flexDirection: 'column', minHeight: '0', flex: '1 1 auto' } });
    chatPanel.appendChild(chatBody);
    mountChat(chatBody, { variant: 'view', prompts: 6 });

    const layout = el('div', { className: 'agent-layout' }, configPanel, chatPanel);
    view.appendChild(layout);
    main.appendChild(view);
    loadAgentConfig(app.epoch);
  }

  async function loadAgentConfig(epoch) {
    const host = $('#agent-config');
    if (!host) return;
    try {
      const raw = await api('GET', '/api/agent/config');
      if (app.epoch !== epoch) return;
      const cfg = normalizeAgentConfig(raw);
      app.ui.agent.config = cfg;
      let selected = app.params.provider || app.ui.agent.selected || cfg.active_provider || (cfg.presets[0] && cfg.presets[0].id);
      if (!cfg.presets.some((p) => p.id === selected) && !cfg.providers.some((p) => p.id === selected)) {
        selected = cfg.presets[0] ? cfg.presets[0].id : selected;
      }
      app.ui.agent.selected = selected;
      syncParams({ provider: selected });
      renderAgentConfig(host, epoch);
      updateAgentChatChrome();
    } catch (error) {
      if (app.epoch !== epoch) return;
      clear(host);
      host.appendChild(emptyState('alert', 'Could not load provider config', error.message || String(error),
        el('button', { className: 'btn', type: 'button', onClick: () => loadAgentConfig(epoch) }, icon('refresh'), 'Retry')));
    }
  }

  function presetFor(cfg, id) {
    return cfg.presets.find((p) => p.id === id) || DEFAULT_PRESETS.find((p) => p.id === id) || {
      id, label: id, kind: 'openai_compatible', base_url: '', default_model: '', needs_key: false, notes: '',
    };
  }

  function providerDraft(cfg, id) {
    const existing = cfg.providers.find((p) => p.id === id);
    const preset = presetFor(cfg, id);
    if (existing) return Object.assign({ needs_key: preset.needs_key }, existing);
    return {
      id: preset.id,
      label: preset.label,
      kind: preset.kind,
      base_url: preset.base_url,
      model: preset.default_model,
      api_key_env: preset.env_var || '',
      has_key: false,
      api_key_masked: '',
      notes: preset.notes,
      needs_key: preset.needs_key,
      headers: [],
    };
  }

  function renderAgentConfig(host, epoch) {
    const cfg = app.ui.agent.config;
    if (!host || !cfg) return;
    const previousScroll = host.querySelector('.agent-config-scroll');
    const scrollTop = previousScroll ? previousScroll.scrollTop : 0;
    clear(host);
    const selected = app.ui.agent.selected;
    const activeProvider = cfg.providers.find((p) => p.id === cfg.active_provider) || cfg.providers[0];
    host.appendChild(el('div', { className: 'panel-head' },
      el('div', { className: 'panel-title' }, icon('settings'), el('span', { text: 'Model provider' })),
      activeProvider ? el('span', { className: 'chip chip-green' }, el('span', { className: 'live-dot' }), activeProvider.label) : el('span', { className: 'chip chip-muted', text: 'not configured' })
    ));

    const scroll = el('div', { className: 'agent-config-scroll' });
    host.appendChild(scroll);

    const presets = cfg.presets.slice();
    if (selected && !presets.some((p) => p.id === selected)) {
      presets.push({ id: selected, label: (providerDraft(cfg, selected) || {}).label || selected, kind: 'openai_compatible', notes: '' });
    }
    const grid = el('div', { className: 'preset-grid' });
    for (const preset of presets) {
      const configured = cfg.providers.find((p) => p.id === preset.id);
      const isActive = cfg.active_provider === preset.id;
      grid.appendChild(el('button', {
        className: 'provider-card' + (selected === preset.id ? ' active' : ''),
        type: 'button',
        'aria-pressed': selected === preset.id ? 'true' : 'false',
        title: preset.notes || preset.label,
        onClick: () => {
          app.ui.agent.selected = preset.id;
          app.ui.agent.testResult = null;
          syncParams({ provider: preset.id });
          renderAgentConfig(host, epoch);
        },
      },
        el('span', { className: 'provider-name', text: preset.label }),
        el('span', { className: 'provider-kind', text: configured ? (configured.model || preset.kind) : preset.kind }),
        configured && configured.has_key ? el('span', { className: 'key-status' }, icon('key'), 'saved') : null,
        isActive ? el('span', { className: 'key-status', style: { color: 'var(--accent)' } }, 'active') : null
      ));
    }
    scroll.appendChild(grid);
    scroll.appendChild(el('div', { className: 'config-divider' }));

    const draft = providerDraft(cfg, selected);
    const presetsNote = presetFor(cfg, selected);
    const labelInput = el('input', { className: 'input', value: draft.label || presetFor(cfg, selected).label, 'aria-label': 'Provider label' });
    const modelInput = el('input', { className: 'input mono', value: draft.model || '', 'aria-label': 'Model name', placeholder: 'model id' });
    const baseInput = el('input', { className: 'input mono', value: draft.base_url || '', 'aria-label': 'Base URL', placeholder: 'https://api.example.com/v1' });
    const envInput = el('input', { className: 'input mono', value: draft.api_key_env || presetsNote.env_var || '', 'aria-label': 'API key environment variable', placeholder: 'OPENAI_API_KEY' });
    const keyInput = el('input', {
      className: 'input mono', type: 'password', autocomplete: 'new-password', spellcheck: 'false',
      placeholder: draft.has_key ? '•••••••• saved — leave blank to keep' : (presetsNote.needs_key === false ? 'No key needed for this endpoint' : 'Paste an API key'),
      'aria-label': 'API key (write-only)',
    });
    const maxSteps = el('input', { className: 'input mono', type: 'number', min: '1', max: '32', value: String(cfg.max_steps || 8), 'aria-label': 'Maximum tool steps' });
    const temperature = el('input', { className: 'input mono', type: 'number', min: '0', max: '2', step: '0.1', value: String(cfg.temperature != null ? cfg.temperature : 0.2), 'aria-label': 'Temperature' });
    const errorHost = el('div', {});

    scroll.appendChild(el('div', { className: 'form-stack' },
      el('div', { className: 'form-grid' },
        labeledField('Label', labelInput),
        labeledField('Model', modelInput)
      ),
      labeledField('Base URL', baseInput, presetsNote.kind === 'openai_compatible' && presetsNote.id !== 'openai' ? 'OpenAI-compatible root URL, including /v1 when required.' : ''),
      labeledField('API key', el('div', {},
        keyInput,
        draft.has_key ? el('div', { className: 'key-status', style: { marginTop: '4px' } }, icon('lock'), 'A key is stored locally · the API never returns it') : null
      ), 'Write-only. Sent only to the endpoint you configure, never to GraphCraft.'),
      labeledField('Key env var', envInput, 'Optional fallback. The server resolves this environment variable if no stored key is set.'),
      el('div', { className: 'config-divider' }),
      el('div', { className: 'form-grid' },
        labeledField('Max tool steps', maxSteps, 'Per conversation turn.'),
        labeledField('Temperature', temperature, 'Provider sampling setting.')
      ),
      errorHost,
      el('div', { className: 'form-actions' },
        el('button', {
          className: 'btn btn-primary', type: 'button',
          onClick: (event) => saveProviderConfig(event.currentTarget, {
            selected, draft, labelInput, modelInput, baseInput, envInput, keyInput, maxSteps, temperature, errorHost, host, epoch,
          }),
        }, icon('check'), 'Save configuration'),
        el('button', {
          className: 'btn', type: 'button',
          onClick: (event) => testProviderConnection(event.currentTarget, selected, errorHost, host, epoch),
        }, icon('globe'), 'Test connection')
      ),
      el('div', { id: 'agent-test-host' }, app.ui.agent.testResult ? renderTestResult(app.ui.agent.testResult) : null),
      el('div', { className: 'privacy-note' },
        icon('shield'),
        el('div', {},
          el('strong', { text: 'Private by default. ' }),
          'Keys are stored in secrets.json under the local workspace root (mode 0600 where the OS supports it) and are never returned by the HTTP API. The only outbound request is to the model endpoint you choose. No telemetry, no GraphCraft account.'
        )
      ),
      el('div', { className: 'field-hint', text: 'Configuration is masked on the wire. If you paste a new key, the old one is replaced on save; leaving the field blank keeps the stored key.' })
    ));
    scroll.scrollTop = scrollTop;
  }

  function renderTestResult(result) {
    const ok = !!result.ok;
    return el('div', { className: 'test-result ' + (ok ? 'ok' : 'error') },
      icon(ok ? 'check-circle' : 'x-circle'),
      el('div', {},
        ok ? 'Connected · ' + (result.model || 'model') + ' · ' + fmtMs(result.latency_ms || 0) : (result.error || 'Connection failed')
      )
    );
  }

  function updateAgentTestHost() {
    const host = $('#agent-test-host');
    if (!host) return;
    clear(host);
    if (app.ui.agent.testResult) host.appendChild(renderTestResult(app.ui.agent.testResult));
  }

  async function saveProviderConfig(button, ctx) {
    if (!guardCapability('write')) return;
    const cfg = app.ui.agent.config;
    if (!cfg) return;
    const label = ctx.labelInput.value.trim();
    const model = ctx.modelInput.value.trim();
    const baseUrl = ctx.baseInput.value.trim();
    clear(ctx.errorHost);
    const errors = [];
    if (!label) errors.push('a label');
    if (!model) errors.push('a model');
    if (!baseUrl) errors.push('a base URL');
    if (baseUrl) {
      try { new URL(baseUrl); } catch { errors.push('a valid base URL'); }
    }
    if (errors.length) {
      ctx.errorHost.appendChild(el('div', { className: 'form-error' }, icon('alert'), el('span', { text: 'Provide ' + errors.join(', ') + '.' })));
      return;
    }
    const provider = Object.assign({}, providerDraft(cfg, ctx.selected), {
      id: ctx.selected,
      label,
      model,
      base_url: baseUrl,
      api_key_env: ctx.envInput.value.trim(),
    });
    delete provider.api_key;
    const typedKey = ctx.keyInput.value;
    if (typedKey.trim()) provider.api_key = typedKey.trim();
    const wireProviders = cfg.providers.filter((p) => p.id !== ctx.selected).concat([provider]).map((p) => {
      const wire = {
        id: p.id,
        label: p.label,
        kind: p.kind || 'openai_compatible',
        base_url: p.base_url || '',
        model: p.model || '',
        api_key_env: p.api_key_env || '',
        headers: Array.isArray(p.headers) ? p.headers : [],
      };
      if (p.api_key) wire.api_key = p.api_key;
      return wire;
    });
    if (button) button.dataset.loading = 'true';
    try {
      const raw = await api('PUT', '/api/agent/config', {
        active_provider: ctx.selected,
        providers: wireProviders,
        max_steps: Number(ctx.maxSteps.value) || 8,
        temperature: Number(ctx.temperature.value),
      });
      if (app.epoch !== ctx.epoch) return;
      const next = normalizeAgentConfig(raw);
      app.ui.agent.config = next;
      app.ui.agent.selected = ctx.selected;
      app.ui.agent.testResult = null;
      renderAgentConfig(ctx.host, ctx.epoch);
      updateChrome();
      updateAgentChatChrome();
      toast('Saved ' + label + ' provider configuration', 'success', 'Provider saved');
      refreshWorkspace(false);
    } catch (error) {
      clear(ctx.errorHost);
      ctx.errorHost.appendChild(el('div', { className: 'form-error' }, icon('alert'), el('span', { text: error.message || 'Could not save provider.' })));
    } finally {
      if (button) button.dataset.loading = 'false';
    }
  }

  async function testProviderConnection(button, selected, errorHost, host, epoch) {
    const cfg = app.ui.agent.config;
    if (!cfg) return;
    const saved = cfg.providers.find((p) => p.id === selected);
    if (!saved) {
      toast('Save this provider before testing its saved configuration.', 'info', 'Save first');
      return;
    }
    if (button) button.dataset.loading = 'true';
    clear(errorHost);
    try {
      const result = await api('POST', '/api/agent/test', { provider: selected });
      if (app.epoch !== epoch) return;
      app.ui.agent.testResult = {
        ok: !!result.ok,
        model: result.model || saved.model,
        latency_ms: result.latency_ms || 0,
        error: result.error || '',
      };
      updateAgentTestHost();
      updateAgentChatChrome();
      toast(result.ok ? 'Connected to ' + (result.model || saved.model) : (result.error || 'Connection failed'), result.ok ? 'success' : 'error', result.ok ? 'Connection OK' : 'Connection failed');
    } catch (error) {
      if (app.epoch !== epoch) return;
      app.ui.agent.testResult = { ok: false, error: error.message || String(error) };
      updateAgentTestHost();
      toast(error.message || 'Connection failed', 'error', 'Connection failed');
    } finally {
      if (button) button.dataset.loading = 'false';
    }
  }

  function updateAgentChatChrome() {
    const provider = providerSummary();
    const chip = $('#agent-chat-provider');
    if (chip) chip.textContent = provider ? provider.label + ' · ' + provider.model : 'no provider';
    const label = $('#agent-provider-label');
    if (label) label.textContent = provider ? provider.label + ' · ' + provider.model : 'Local tools · no provider';
  }

  /* --- chat surface ------------------------------------------------------ */

  function mountChat(host, options) {
    if (!host) return null;
    const opts = options || {};
    const root = el('div', { className: 'chat-surface' });
    const scroll = el('div', {
      className: 'chat-scroll', role: 'log', 'aria-label': 'Agent conversation',
    });
    const live = el('div', { className: 'sr-only', role: 'status', 'aria-live': 'polite' });
    const input = el('textarea', {
      className: 'chat-input', rows: '1',
      placeholder: opts.compact ? 'Ask about your lake…' : 'Ask anything about your lake, pipelines, streams or report…',
      'aria-label': 'Message the agent',
    });
    const send = el('button', { className: 'chat-send', type: 'button', 'aria-label': 'Send message' }, icon('send'));
    const stop = el('button', { className: 'btn btn-sm chat-stop', type: 'button', 'aria-label': 'Stop generation' }, icon('stop'), 'Stop');
    stop.hidden = true;
    const hint = el('span', { className: 'chat-hint' },
      el('kbd', { text: '↵' }), ' send · ', el('kbd', { text: '⇧↵' }), ' newline');
    const composer = el('div', { className: 'chat-composer' },
      el('div', { className: 'chat-input-shell' },
        input,
        el('div', { className: 'chat-input-foot' }, hint, stop, send)
      )
    );
    root.append(scroll, composer, live);
    host.appendChild(root);

    const mount = { root, scroll, input, send, stop, live, options: opts, lastCount: 0 };
    app.chat.mounts.push(mount);

    const submit = () => {
      const text = input.value.trim();
      if (!text || app.chat.running) return;
      sendChat(text);
    };
    send.addEventListener('click', submit);
    stop.addEventListener('click', stopChat);
    input.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' && !event.shiftKey) {
        event.preventDefault();
        submit();
      }
      if ((event.metaKey || event.ctrlKey) && event.key === 'Enter') {
        event.preventDefault();
        submit();
      }
    });
    input.addEventListener('input', () => {
      input.style.height = 'auto';
      input.style.height = Math.min(input.scrollHeight, 140) + 'px';
    });
    renderChatMessages(mount, true);
    return mount;
  }

  function renderAllChats(force) {
    app.chat.mounts = app.chat.mounts.filter((mount) => mount && document.contains(mount.root));
    for (const mount of app.chat.mounts) renderChatMessages(mount, force);
  }

  function renderChatMessages(mount, force) {
    const scroll = mount.scroll;
    const nearBottom = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 90;
    const wasCount = mount.lastCount;
    clear(scroll);
    if (!app.chat.messages.length) {
      scroll.appendChild(renderChatEmpty(mount));
    } else {
      for (const message of app.chat.messages) scroll.appendChild(renderChatMessage(message));
      if (app.chat.running) {
        scroll.appendChild(el('div', { className: 'streaming-row' },
          el('span', { className: 'dots' }, el('span'), el('span'), el('span')),
          el('span', { text: 'Working through the local tools…' })
        ));
      }
    }
    mount.send.disabled = app.chat.running || !canUseAgent();
    mount.send.setAttribute('aria-disabled', mount.send.disabled ? 'true' : 'false');
    mount.stop.hidden = !app.chat.running;
    const blocked = !canUseAgent();
    mount.input.disabled = blocked;
    mount.input.placeholder = blocked ? 'The agent is disabled for the viewer role' : (mount.options.compact ? 'Ask about your lake…' : 'Ask anything about your lake, pipelines, streams or report…');
    const last = app.chat.messages[app.chat.messages.length - 1];
    const liveText = app.chat.running
      ? 'Studio is responding.'
      : (last && last.role === 'assistant'
        ? (last.status === 'error' ? 'Response failed.' : last.status === 'stopped' ? 'Generation stopped.' : last.status === 'done' ? 'Response complete.' : '')
        : '');
    if (mount.live && mount.live.textContent !== liveText) mount.live.textContent = liveText;
    mount.lastCount = app.chat.messages.length;
    const shouldStick = force || nearBottom || app.chat.messages.length > wasCount;
    if (shouldStick) {
      requestAnimationFrame(() => { scroll.scrollTop = scroll.scrollHeight; });
    }
    app.chat.scrollForce = false;
  }

  function renderChatEmpty(mount) {
    const prompts = SUGGESTIONS.slice(0, mount.options.prompts || 4);
    return el('div', { className: 'chat-empty' },
      el('div', { className: 'chat-orb' }, icon('agent')),
      el('div', { className: 'chat-empty-title', text: mount.options.compact ? 'What should we build?' : 'Ask your workspace' }),
      el('div', { className: 'chat-empty-text', text: 'I read the same Delta catalog, pipeline DAGs, streams and report model the UI edits. Every tool result is grounded in real tables and columns.' }),
      el('div', { className: 'chat-prompts' },
        prompts.map((prompt) => el('button', {
          className: 'chat-prompt', type: 'button', onClick: () => sendChat(prompt),
        }, prompt))
      )
    );
  }

  function renderChatMessage(message) {
    const user = message.role === 'user';
    const wrap = el('div', { className: 'msg ' + (user ? 'msg-user' : 'msg-assistant') });
    wrap.appendChild(user
      ? el('span', { className: 'msg-avatar', text: 'You' })
      : el('span', { className: 'msg-avatar' }, icon('agent'))
    );
    const content = el('div', { className: 'msg-content' },
      el('div', { className: 'msg-role', text: user ? 'You' : 'Studio' })
    );
    if (user) {
      const bubble = el('div', { className: 'bubble', text: message.text, style: { whiteSpace: 'pre-wrap' } });
      content.appendChild(bubble);
    } else {
      if (message.thinking) {
        const details = el('details', { className: 'thinking' },
          el('summary', {}, icon('chevron-right'), 'Thinking · ' + String(message.thinking).length + ' chars'),
          el('div', { className: 'thinking-body', text: message.thinking })
        );
        content.appendChild(details);
      }
      for (const tool of message.tools || []) content.appendChild(renderToolCard(tool));
      if (message.text) {
        const bubble = el('div', { className: 'bubble' });
        renderMarkdownInto(bubble, message.text);
        if (message.status === 'running') bubble.appendChild(el('span', { className: 'stream-caret' }));
        content.appendChild(bubble);
      } else if (message.status === 'running' && !(message.tools || []).length && !message.thinking) {
        content.appendChild(el('div', { className: 'bubble' },
          el('span', { className: 'dots' }, el('span'), el('span'), el('span'))));
      }
      if (message.error) {
        content.appendChild(el('div', { className: 'chat-error' }, icon('alert'), el('div', { text: message.error })));
      }
      if (message.status === 'stopped') {
        content.appendChild(el('div', { className: 'field-hint', text: 'Stopped by you. The server-side job may finish in the background.' }));
      }
      const usage = normalizeUsage(message.usage);
      if (usage && message.status !== 'running') {
        content.appendChild(el('div', { className: 'usage-line' },
          icon('cpu'),
          el('span', { text: fmtInt(usage.prompt) + ' in · ' + fmtInt(usage.completion) + ' out' }),
          el('span', { className: 'dot' }),
          el('span', { text: (message.tools || []).length + ' tools' }),
          el('span', { className: 'dot' }),
          el('span', { text: message.status === 'done' ? 'done' : message.status })
        ));
      }
      if (message.text) {
        content.appendChild(el('div', { className: 'msg-actions' },
          el('button', {
            className: 'btn btn-ghost', type: 'button',
            onClick: async () => {
              const ok = await copyText(message.text);
              toast(ok ? 'Copied assistant response' : 'Clipboard unavailable', ok ? 'success' : 'error');
            },
          }, icon('copy'), 'Copy')
        ));
      }
    }
    wrap.appendChild(content);
    return wrap;
  }

  function renderToolCard(tool) {
    const status = tool.status || 'running';
    return el('div', { className: 'tool-card' },
      el('div', { className: 'tool-head' },
        icon('terminal'),
        el('span', { className: 'tool-name', text: tool.name || 'tool' }),
        el('span', { className: 'tool-status ' + status, text: status })
      ),
      tool.args != null ? el('div', { className: 'tool-body' },
        el('div', { className: 'tool-label', text: 'Arguments' }),
        el('pre', { className: 'tool-pre', text: jsonPreview(tool.args, 600) })
      ) : null,
      tool.preview != null && tool.preview !== '' ? el('div', { className: 'tool-body' },
        el('div', { className: 'tool-label', text: 'Result' }),
        el('pre', { className: 'tool-pre', text: jsonPreview(tool.preview, 900) })
      ) : null,
      tool.error ? el('div', { className: 'tool-body' },
        el('div', { className: 'tool-label', text: 'Error' }),
        el('pre', { className: 'tool-pre', style: { color: 'var(--red)' }, text: String(tool.error) })
      ) : null
    );
  }

  function appendInline(parent, text) {
    const pattern = /(\*\*[^*]+\*\*|`[^`]+`)/g;
    let last = 0;
    let match;
    while ((match = pattern.exec(text))) {
      if (match.index > last) parent.appendChild(document.createTextNode(text.slice(last, match.index)));
      const token = match[0];
      if (token.startsWith('**')) parent.appendChild(el('strong', { text: token.slice(2, -2) }));
      else parent.appendChild(el('code', { text: token.slice(1, -1) }));
      last = match.index + token.length;
    }
    if (last < text.length) parent.appendChild(document.createTextNode(text.slice(last)));
  }

  function renderMarkdownInto(host, text) {
    const lines = String(text || '').split('\n');
    let paragraph = [];
    const flush = () => {
      if (!paragraph.length) return;
      const p = el('p');
      paragraph.forEach((line, i) => {
        if (i) p.appendChild(el('br'));
        appendInline(p, line);
      });
      host.appendChild(p);
      paragraph = [];
    };
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      if (/^\s*```/.test(line)) {
        flush();
        const code = [];
        i++;
        while (i < lines.length && !/^\s*```/.test(lines[i])) { code.push(lines[i]); i++; }
        host.appendChild(el('pre', { text: code.join('\n') }));
        continue;
      }
      if (!line.trim()) { flush(); continue; }
      if (/^\s*[-*]\s+/.test(line)) {
        flush();
        const ul = el('ul');
        while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
          const item = el('li');
          appendInline(item, lines[i].replace(/^\s*[-*]\s+/, ''));
          ul.appendChild(item);
          i++;
        }
        i--;
        host.appendChild(ul);
        continue;
      }
      if (/^#{1,4}\s+/.test(line)) {
        flush();
        const p = el('p');
        appendInline(p, line.replace(/^#{1,4}\s+/, ''));
        p.style.fontWeight = '620';
        host.appendChild(p);
        continue;
      }
      paragraph.push(line);
    }
    flush();
  }

  function chatHistory() {
    return app.chat.messages
      .filter((m) => m.role === 'user' || (m.role === 'assistant' && m.text))
      .slice(-12)
      .map((m) => ({ role: m.role, content: m.text, tool_calls: [], tool_call_id: null, name: null }));
  }

  async function sendChat(prompt) {
    const text = String(prompt || '').trim();
    if (!text || app.chat.running) return;
    if (!guardCapability('agent')) return;
    const history = chatHistory();
    const generation = ++app.chat.generation;
    app.chat.messages.push({ role: 'user', text });
    const assistant = {
      role: 'assistant', text: '', thinking: '', tools: [], usage: null,
      status: 'running', error: '',
    };
    app.chat.messages.push(assistant);
    app.chat.running = true;
    app.chat.jobId = null;
    app.chat.cursor = 0;
    app.chat.scrollForce = true;
    for (const mount of app.chat.mounts) {
      mount.input.value = '';
      mount.input.style.height = 'auto';
    }
    renderAllChats(true);
    try {
      const response = await api('POST', '/api/agent/chat', { message: text, history });
      if (generation !== app.chat.generation) return;
      const jobId = response && (response.job_id || response.jobId || response.id);
      if (!jobId) throw new Error('The server did not return a job id.');
      app.chat.jobId = jobId;
      scheduleChatPoll(generation, 500);
    } catch (error) {
      if (generation !== app.chat.generation) return;
      app.chat.running = false;
      assistant.status = 'error';
      assistant.error = error.message || String(error);
      renderAllChats(true);
      toast(error.message || 'Agent request failed', 'error', 'Agent error');
    }
  }

  function scheduleChatPoll(generation, delay) {
    clearTimeout(app.chat.timer);
    app.chat.timer = setTimeout(async () => {
      if (!app.chat.running || generation !== app.chat.generation) return;
      const assistant = app.chat.messages[app.chat.messages.length - 1];
      if (!assistant || assistant.role !== 'assistant') return;
      try {
        const response = await api('GET', '/api/agent/jobs/' + encodeURIComponent(app.chat.jobId) + '?after=' + app.chat.cursor);
        if (!app.chat.running || generation !== app.chat.generation) return;
        const events = Array.isArray(response.events) ? response.events : [];
        handleAgentEvents(events, assistant);
        app.chat.cursor += events.length;
        if (response.done) {
          finishChat(assistant, response.error);
          return;
        }
        if (response.error) {
          assistant.error = String(response.error);
          assistant.status = 'error';
          finishChat(assistant, response.error);
          return;
        }
        renderAllChats(false);
        if (events.length) app.chat.scrollForce = true;
        scheduleChatPoll(generation, 500);
      } catch (error) {
        if (!app.chat.running || generation !== app.chat.generation) return;
        assistant.status = 'error';
        assistant.error = error.message || String(error);
        app.chat.running = false;
        renderAllChats(true);
        toast(error.message || 'Lost connection to the agent job', 'error', 'Agent error');
      }
    }, delay);
  }

  function finishChat(assistant, error) {
    app.chat.running = false;
    clearTimeout(app.chat.timer);
    app.chat.timer = null;
    if (error) {
      assistant.status = 'error';
      assistant.error = String(error);
    } else if (assistant.status === 'running') {
      assistant.status = 'done';
    }
    if (!assistant.text && !error && !assistant.tools.length) assistant.text = 'Done.';
    app.chat.scrollForce = true;
    renderAllChats(true);
    refreshWorkspace(false);
  }

  function handleAgentEvents(events, assistant) {
    for (const rawEvent of events) {
      const parsed = normalizeAgentEvent(rawEvent);
      if (!parsed) continue;
      const { type, payload } = parsed;
      if (type === 'token' || type === 'text' || type === 'delta') {
        assistant.text += payloadText(payload);
      } else if (type === 'thinking' || type === 'reasoning') {
        assistant.thinking += payloadText(payload);
      } else if (type === 'toolstart' || type === 'toolcall') {
        assistant.tools.push({
          name: payload.name || payload.tool || 'tool',
          args: payload.args != null ? payload.args : payload.arguments,
          status: 'running',
          preview: null,
          error: null,
        });
      } else if (type === 'toolend' || type === 'toolresult') {
        const name = payload.name || payload.tool || 'tool';
        let tool = null;
        for (let i = assistant.tools.length - 1; i >= 0; i--) {
          if (assistant.tools[i].status === 'running' && (!name || assistant.tools[i].name === name)) { tool = assistant.tools[i]; break; }
        }
        if (!tool) {
          tool = { name, args: null, status: 'running', preview: null, error: null };
          assistant.tools.push(tool);
        }
        tool.status = payload.ok === false ? 'error' : 'ok';
        tool.preview = payload.preview != null ? payload.preview : (payload.result != null ? payload.result : null);
        tool.error = payload.error || null;
      } else if (type === 'usage') {
        assistant.usage = payload;
      } else if (type === 'done') {
        if (!assistant.text && payload.text) assistant.text = payload.text;
        if (payload.usage) assistant.usage = payload.usage;
        if (payload.error) assistant.error = String(payload.error);
      } else if (type === 'error') {
        assistant.error = payload.message || payload.error || payloadText(payload) || 'Agent error';
      } else if (payload && payloadText(payload)) {
        assistant.text += payloadText(payload);
      }
    }
  }

  function normalizeAgentEvent(raw) {
    if (raw == null) return null;
    if (typeof raw === 'string') return { type: 'token', payload: raw };
    let source = raw;
    if (raw.data && typeof raw.data === 'object') source = raw.data;
    else if (raw.event && typeof raw.event === 'object' && (raw.event.type || raw.event.kind || raw.event.tag)) source = raw.event;
    if (!source || typeof source !== 'object') return null;
    let type = source.type || source.kind || source.event_type || source.tag;
    let payload = source;
    if (!type) {
      const keys = Object.keys(source);
      const known = keys.find((key) => /^(token|text|delta|thinking|reasoning|toolstart|tool_start|toolcall|toolend|tool_end|toolresult|usage|done|error)$/i.test(key));
      if (known) {
        type = known;
        payload = source[known];
      }
    }
    if (!type) return null;
    const normalized = String(type).toLowerCase().replace(/[_-]/g, '');
    if (payload == null) payload = source;
    return { type: normalized, payload };
  }

  function payloadText(payload) {
    if (payload == null) return '';
    if (typeof payload === 'string') return payload;
    if (typeof payload === 'number') return String(payload);
    const keys = ['text', 'delta', 'content', 'token', 'message'];
    for (const key of keys) if (typeof payload[key] === 'string') return payload[key];
    return '';
  }

  function stopChat() {
    if (!app.chat.running) return;
    app.chat.generation++;
    app.chat.running = false;
    clearTimeout(app.chat.timer);
    app.chat.timer = null;
    const assistant = app.chat.messages[app.chat.messages.length - 1];
    if (assistant && assistant.role === 'assistant') assistant.status = 'stopped';
    app.chat.jobId = null;
    app.chat.cursor = 0;
    app.chat.scrollForce = true;
    renderAllChats(true);
    toast('Generation stopped locally', 'info', 'Stopped');
    refreshWorkspace(false);
  }

  function clearChat() {
    if (app.chat.running) stopChat();
    app.chat.messages = [];
    app.chat.jobId = null;
    app.chat.cursor = 0;
    app.chat.running = false;
    app.chat.scrollForce = true;
    renderAllChats(true);
    toast('Conversation cleared', 'info', 'New conversation');
  }

  /* ======================================================================
     Section 15 — platform views: plugins, members, jobs, audit, lineage
     ====================================================================== */

  function pluginSlug(value) {
    return String(value || '').toLowerCase().trim()
      .replace(/[\s_.]+/g, '-')
      .replace(/[^a-z0-9-]+/g, '')
      .replace(/^-+|-+$/g, '')
      .slice(0, 64) || 'plugin';
  }

  function normalizePlugin(raw) {
    const source = raw || {};
    const manifest = source.manifest || source;
    const tools = (manifest.tools || []).map((tool) => {
      if (typeof tool === 'string') return { name: tool, description: '' };
      return { name: tool.name || tool.id || 'tool', description: tool.description || '' };
    });
    return {
      id: String(manifest.id || source.id || ''),
      name: manifest.name || manifest.id || 'Plugin',
      version: manifest.version || '0.0.0',
      description: manifest.description || '',
      kind: String(manifest.kind || 'connector').toLowerCase(),
      capabilities: (manifest.capabilities || []).map(String),
      tools,
      enabled: source.enabled !== false,
      installed_at: source.installed_at || source.installedAt || 0,
      path: source.path || '',
      last_error: source.last_error || source.lastError || null,
    };
  }

  function pluginKindIcon(kind) {
    if (kind === 'visual') return 'report';
    if (kind === 'tool') return 'terminal';
    return 'plug';
  }

  function readOnlyBanner(need) {
    if (need === 'write' && !canWrite()) {
      return el('div', { className: 'readonly-banner' }, icon('lock'),
        'Read-only workspace content · ' + roleLabel() + ' can browse and query but cannot create, edit or delete. Ask an admin for editor access.');
    }
    if (need === 'run' && !canRun()) {
      return el('div', { className: 'readonly-banner' }, icon('lock'),
        'Viewer role · runs, flushes and job actions are disabled. Ask an admin for operator access.');
    }
    if (need === 'agent' && !canUseAgent()) {
      return el('div', { className: 'readonly-banner' }, icon('lock'),
        'Viewer role · the agent is disabled. Editing and running are not available to viewers.');
    }
    return null;
  }

  function platformError(host, title, error, retry) {
    clear(host);
    host.appendChild(el('div', { className: 'panel' },
      emptyState('alert', title || 'Could not load this area', (error && error.message) || String(error || ''),
        retry ? el('button', { className: 'btn', type: 'button', onClick: retry }, icon('refresh'), 'Retry') : null)
    ));
  }

  async function handlePlatformAuth(error) {
    if (error && error.status === 401) {
      await showLogin('Your session expired. Sign in to continue.');
      return true;
    }
    return false;
  }

  /* --- Plugins ----------------------------------------------------------- */

  function renderPluginsView(main) {
    const view = el('div', { className: 'view' });
    const head = el('div', { className: 'view-head' },
      el('div', {},
        el('div', { className: 'view-title-row' }, el('h1', { className: 'view-title', text: 'Plugins' }),
          el('span', { className: 'badge badge-2', text: 'Local code' })),
        el('div', { className: 'view-sub', text: 'Connectors, tools and visual metadata plugins run as local JSON-RPC processes. Agents can scaffold, write, install and test them on request.' })
      ),
      el('div', { className: 'view-actions' },
        isAdmin() ? [
          el('button', { className: 'btn btn-ghost', type: 'button', onClick: () => loadPlugins(app.epoch, true) }, icon('refresh'), 'Refresh'),
          el('button', { className: 'btn', type: 'button', onClick: () => openInstallPluginDialog(app.epoch) }, icon('package'), 'Install'),
          el('button', { className: 'btn btn-primary', type: 'button', onClick: () => openScaffoldPluginDialog(app.epoch) }, icon('plus'), 'Scaffold'),
        ] : null
      )
    );
    view.appendChild(head);
    main.appendChild(view);

    if (!isAdmin()) {
      view.appendChild(el('div', { className: 'panel access-denied' },
        el('div', { className: 'access-denied-icon' }, icon('lock')),
        el('h2', { text: 'Plugins are admin-only' }),
        el('p', { text: 'Installing local code is an administrator action. You are signed in as ' + roleLabel() + ' on ' + (activeWorkspace() ? activeWorkspace().name : 'this workspace') + '. Ask a workspace admin to install or enable plugins.' }),
        el('div', { className: 'empty-actions' }, el('a', { className: 'btn btn-ghost', href: '#/home' }, icon('home'), 'Back to Home'))
      ));
      return;
    }

    view.appendChild(el('div', { className: 'panel', style: { marginBottom: '12px' } },
      el('div', { className: 'plugin-note' },
        icon('shield'),
        el('div', {},
          el('strong', { text: 'Plugins are trusted local code. ' }),
          'Capabilities such as ', el('code', { text: 'network' }), ', ', el('code', { text: 'lake.write' }), ' and ', el('code', { text: 'secrets:<name>' }),
          ' are declared in the manifest and every install, enable and call is written to the audit log. They are not sandboxed yet — review the source before installing anything you did not write.'
        )
      )
    ));

    const systemInput = el('input', { className: 'input', placeholder: 'System, e.g. SAP OData', 'aria-label': 'Target system for a connector plugin' });
    const agentButton = el('button', { className: 'btn btn-primary', type: 'button', onClick: () => {
      if (!guardCapability('agent')) return;
      const system = systemInput.value.trim() || 'our system';
      const prompt = 'Read the plugin guide, then build me a connector plugin for ' + system + '. Ask me which system and endpoint to connect to before you write any code.';
      prefillAgentPrompt(prompt);
    } }, icon('agent'), 'Build a plugin with the agent');
    gateButton(agentButton, 'agent', 'build plugins with the agent');
    view.appendChild(el('div', { className: 'panel', style: { marginBottom: '12px' } },
      el('div', { className: 'plugin-agent' },
        el('div', { className: 'plugin-agent-copy' },
          el('strong', { text: 'Build a plugin with the agent' }),
          el('span', { text: 'The agent reads the plugin guide, asks for the system and endpoint, scaffolds the files, then installs and tests the plugin.' })
        ),
        el('div', { className: 'plugin-agent-form' }, systemInput, agentButton)
      )
    ));

    view.appendChild(el('div', { className: 'summary-row' },
      el('span', { className: 'chip chip-accent' }, icon('plug'), el('span', { id: 'plugin-count', text: '—' })),
      el('span', { className: 'chip' }, icon('shield'), 'Capabilities declared'),
      el('span', { className: 'chip' }, icon('activity'), 'Audited'),
      el('span', { className: 'toolbar-spacer' }),
      el('span', { className: 'plugin-count', id: 'plugin-updated', text: 'Local registry' })
    ));
    const cards = el('div', { id: 'plugin-cards' }, makeSkeleton(6));
    view.appendChild(cards);
    loadPlugins(app.epoch, false);
  }

  async function loadPlugins(epoch, manual) {
    const host = $('#plugin-cards');
    if (!host) return;
    if (!app.platform.plugins) {
      clear(host);
      host.appendChild(makeSkeleton(6));
    }
    try {
      const raw = await api('GET', '/api/platform/plugins');
      if (app.epoch !== epoch) return;
      const list = Array.isArray(raw) ? raw : (raw && (raw.plugins || raw.items)) || [];
      app.platform.plugins = list.map(normalizePlugin);
      app.platform.pluginsError = null;
      renderPluginCards(host, epoch);
      const count = $('#plugin-count');
      if (count) count.textContent = app.platform.plugins.length + ' ' + plural(app.platform.plugins.length, 'plugin');
      const updated = $('#plugin-updated');
      if (updated) updated.textContent = 'Local registry · ' + (API.mode === 'mock' ? 'demo data' : 'live');
      updateChrome();
      if (manual) toast('Plugin registry refreshed', 'success', 'Up to date');
    } catch (error) {
      if (app.epoch !== epoch) return;
      if (await handlePlatformAuth(error)) return;
      app.platform.pluginsError = error;
      if (error.status === 403) {
        clear(host);
        host.appendChild(el('div', { className: 'panel access-denied' },
          el('div', { className: 'access-denied-icon' }, icon('lock')),
          el('h2', { text: 'Administrator access required' }),
          el('p', { text: 'The plugin registry is restricted to workspace admins. You are ' + roleLabel() + '.' })
        ));
        return;
      }
      platformError(host, 'Could not load plugins', error, () => loadPlugins(epoch, false));
    }
  }

  function renderPluginCards(host, epoch) {
    clear(host);
    const plugins = app.platform.plugins || [];
    if (!plugins.length) {
      host.appendChild(el('div', { className: 'panel' },
        emptyState('plug', 'No plugins installed', 'Scaffold a plugin to create the manifest and Python entrypoint, or install an existing plugin directory from disk.',
          el('button', { className: 'btn btn-primary', type: 'button', onClick: () => openScaffoldPluginDialog(epoch) }, icon('plus'), 'Scaffold a plugin'))
      ));
      return;
    }
    const grid = el('div', { className: 'plugin-grid' });
    for (const plugin of plugins) grid.appendChild(renderPluginCard(plugin, epoch));
    host.appendChild(grid);
  }

  function renderPluginCard(plugin, epoch) {
    const card = el('div', { className: 'plugin-card' + (plugin.enabled ? '' : ' disabled') });
    const installed = plugin.installed_at ? 'installed ' + relTime(plugin.installed_at) : 'not installed';
    card.appendChild(el('div', { className: 'plugin-head' },
      el('span', { className: 'plugin-icon' }, icon(pluginKindIcon(plugin.kind))),
      el('div', { className: 'plugin-title' },
        el('div', { className: 'plugin-name' }, el('span', { text: plugin.name }),
          el('span', { className: 'badge ' + (plugin.kind === 'connector' ? 'badge-accent' : plugin.kind === 'visual' ? 'badge-amber' : 'badge-2'), text: plugin.kind })),
        el('div', { className: 'plugin-id', text: plugin.id + ' · v' + plugin.version })
      )
    ));
    card.appendChild(el('div', { className: 'plugin-desc', text: plugin.description || 'No description provided in the manifest.' }));
    card.appendChild(el('div', { className: 'plugin-meta' },
      el('span', { className: 'chip ' + (plugin.enabled ? 'chip-green' : 'chip-muted') }, el('span', { className: 'live-dot' }), plugin.enabled ? 'Enabled' : 'Disabled'),
      el('span', { className: 'chip chip-mono', text: 'v' + plugin.version }),
      el('span', { className: 'chip', text: installed })
    ));
    card.appendChild(el('div', { className: 'plugin-section' },
      el('div', { className: 'plugin-section-label', text: 'Capabilities' }),
      plugin.capabilities.length
        ? el('div', { className: 'plugin-caps' }, plugin.capabilities.map((cap) => el('span', { className: 'plugin-cap' }, icon('key'), cap)))
        : el('span', { className: 'field-hint', text: 'None declared — the plugin runs with no host capabilities.' })
    ));
    card.appendChild(el('div', { className: 'plugin-section' },
      el('div', { className: 'plugin-section-label', text: 'Tools' }),
      plugin.tools.length
        ? el('div', { className: 'plugin-tools' }, plugin.tools.map((tool) => el('div', { className: 'plugin-tool' },
          el('code', { text: 'plugin__' + plugin.id + '__' + tool.name }),
          el('span', { text: tool.description || 'No description' })
        )))
        : el('span', { className: 'field-hint', text: 'This plugin exposes no tools.' })
    ));
    card.appendChild(el('div', { className: 'plugin-path', title: plugin.path, text: plugin.path || 'path not reported' }));
    if (plugin.last_error) {
      card.appendChild(el('div', { className: 'plugin-section' },
        el('div', { className: 'plugin-note' }, icon('alert'), el('div', { text: plugin.last_error }))
      ));
    }
    const toggle = el('button', {
      className: 'toggle' + (plugin.enabled ? ' on' : ''),
      type: 'button', role: 'switch', 'aria-checked': plugin.enabled ? 'true' : 'false',
      'aria-label': (plugin.enabled ? 'Disable ' : 'Enable ') + plugin.name,
      onClick: () => togglePlugin(plugin, epoch),
    });
    gateButton(toggle, 'admin', 'enable plugins');
    card.appendChild(el('div', { className: 'plugin-foot' },
      el('span', { className: 'toggle-label' }, toggle, plugin.enabled ? 'Enabled' : 'Disabled'),
      el('span', { className: 'toolbar-spacer' }),
      el('button', {
        className: 'btn btn-sm btn-ghost btn-danger', type: 'button',
        onClick: () => deletePlugin(plugin, epoch),
      }, icon('trash'), 'Delete')
    ));
    return card;
  }

  async function togglePlugin(plugin, epoch) {
    if (!guardCapability('admin')) return;
    try {
      const raw = await api('POST', '/api/platform/plugins/' + encodeURIComponent(plugin.id) + '/enable', { enabled: !plugin.enabled });
      const next = normalizePlugin(raw);
      plugin.enabled = next.enabled;
      toast(plugin.name + (plugin.enabled ? ' enabled' : ' disabled'), plugin.enabled ? 'success' : 'info', 'Plugin updated');
      await loadPlugins(epoch, false);
    } catch (error) {
      if (await handlePlatformAuth(error)) return;
      permissionToast(error, 'Could not update plugin');
    }
  }

  async function deletePlugin(plugin, epoch) {
    if (!guardCapability('admin')) return;
    const ok = await confirmAction({
      title: 'Delete ' + plugin.name + '?',
      message: 'Removes the plugin directory and its manifest from the registry.',
      detail: plugin.path,
      confirmLabel: 'Delete plugin',
    });
    if (!ok) return;
    try {
      await api('DELETE', '/api/platform/plugins/' + encodeURIComponent(plugin.id));
      toast(plugin.name + ' deleted', 'success', 'Plugin removed');
      await loadPlugins(epoch, false);
    } catch (error) {
      if (await handlePlatformAuth(error)) return;
      permissionToast(error, 'Could not delete plugin');
    }
  }

  function openInstallPluginDialog(epoch) {
    if (!guardCapability('admin')) return;
    const path = el('input', { className: 'input mono', placeholder: 'C:\\plugins\\sap-odata', 'aria-label': 'Plugin source path' });
    const errorBox = el('div', { className: 'form-error', hidden: true });
    const body = el('div', { className: 'form-stack' },
      el('div', { className: 'field' },
        el('div', { className: 'field-label', text: 'Source directory' }),
        path,
        el('div', { className: 'field-hint', text: 'The whole directory is copied into <workspace>/plugins/<id>. The manifest id chooses the destination and must not exist yet.' })
      ),
      errorBox,
      el('div', { className: 'plugin-note' }, icon('shield'),
        el('div', {}, el('strong', { text: 'Only install code you trust. ' }), 'Plugins run as local processes with the capabilities declared in their manifest.'))
    );
    let dialog;
    const installAction = async (event) => {
      const button = event.currentTarget;
      const source = path.value.trim();
      errorBox.hidden = true;
      if (!source) { errorBox.textContent = 'Enter the plugin directory to install.'; errorBox.hidden = false; return; }
      button.dataset.loading = 'true';
      try {
        const created = await api('POST', '/api/platform/plugins/install', { path: source });
        const plugin = normalizePlugin(created);
        toast(plugin.name + ' installed', 'success', 'Plugin installed');
        if (dialog) dialog.close();
        await loadPlugins(epoch, false);
      } catch (error) {
        if (await handlePlatformAuth(error)) return;
        errorBox.textContent = error.status === 403 ? 'Your role cannot install plugins.' : (error.message || 'Install failed');
        errorBox.hidden = false;
      } finally {
        button.dataset.loading = 'false';
      }
    };
    dialog = showDialog({
      title: 'Install a plugin from disk',
      subtitle: 'Copy a local plugin directory into the platform registry',
      body,
      actions: [
        { label: 'Cancel', className: 'btn-ghost', onClick: () => dialog.close() },
        { label: 'Install plugin', className: 'btn-primary', onClick: installAction },
      ],
      onClose: () => {},
    });
    setTimeout(() => path.focus(), 0);
  }

  function openScaffoldPluginDialog(epoch) {
    if (!guardCapability('admin')) return;
    const id = el('input', { className: 'input mono', placeholder: 'sap-odata', 'aria-label': 'New plugin id' });
    const kind = el('select', { className: 'select', 'aria-label': 'Plugin kind' },
      el('option', { value: 'connector', text: 'Connector — reach a system and land rows' }),
      el('option', { value: 'tool', text: 'Tool — an operator action for the agent' }),
      el('option', { value: 'visual', text: 'Visual — report page metadata' })
    );
    const result = el('div', { hidden: true });
    const errorBox = el('div', { className: 'form-error', hidden: true });
    const body = el('div', { className: 'form-stack' },
      el('div', { className: 'form-grid' },
        labeledField('Plugin id', id, 'Lowercase, hyphenated. Becomes the plugin directory and tool prefix.'),
        labeledField('Kind', kind, 'Connector, operator tool or visual metadata.')
      ),
      errorBox,
      result,
      el('div', { className: 'plugin-note' }, icon('book'),
        el('div', {}, el('strong', { text: 'Scaffold creates runnable files. ' }), 'plugin.py, manifest.json and README.md with a ping tool and a REST example for connectors. Edit them, then install and enable.'))
    );
    let dialog;
    const createAction = async (event) => {
      const button = event.currentTarget;
      const value = pluginSlug(id.value);
      errorBox.hidden = true;
      if (!value) { errorBox.textContent = 'Enter a plugin id.'; errorBox.hidden = false; return; }
      button.dataset.loading = 'true';
      try {
        const created = await api('POST', '/api/platform/plugins/scaffold', { id: value, kind: kind.value });
        const pathText = (created && (created.path || created.directory)) || ('<workspace>/plugins/' + value + '/');
        result.hidden = false;
        clear(result);
        result.appendChild(el('div', { className: 'field-label', text: 'Created at' }));
        result.appendChild(el('div', { className: 'mono-block', text: pathText }));
        result.appendChild(el('div', { className: 'form-actions', style: { marginTop: '8px' } },
          el('button', { className: 'btn btn-sm', type: 'button', onClick: async () => {
            const ok = await copyText(pathText);
            toast(ok ? 'Path copied' : 'Clipboard unavailable', ok ? 'success' : 'error');
          } }, icon('copy'), 'Copy path'),
          el('button', { className: 'btn btn-sm btn-ghost', type: 'button', onClick: () => {
            const prompt = 'Read the plugin guide, then build me a connector plugin for ' + value + '. Ask me which system and endpoint to connect to before you write any code.';
            if (dialog) dialog.close();
            prefillAgentPrompt(prompt);
          } }, icon('agent'), 'Build it with the agent')
        ));
        toast('Scaffolded ' + value, 'success', 'Plugin created');
      } catch (error) {
        if (await handlePlatformAuth(error)) return;
        errorBox.textContent = error.status === 403 ? 'Your role cannot scaffold plugins.' : (error.message || 'Scaffold failed');
        errorBox.hidden = false;
      } finally {
        button.dataset.loading = 'false';
      }
    };
    dialog = showDialog({
      title: 'Scaffold a plugin',
      subtitle: 'Create a runnable starting point for the agent or for you',
      body,
      actions: [
        { label: 'Close', className: 'btn-ghost', onClick: () => dialog.close() },
        { label: 'Scaffold plugin', className: 'btn-primary', onClick: createAction },
      ],
    });
    setTimeout(() => id.focus(), 0);
  }

  function prefillAgentPrompt(text) {
    setAgentOpen(true, true);
    requestAnimationFrame(() => {
      const input = $('#agent-panel .chat-input');
      if (!input) return;
      input.value = text;
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.focus();
      try { input.setSelectionRange(text.length, text.length); } catch { /* not all inputs support it */ }
    });
    toast('Prompt loaded in the agent panel — add details and send when ready.', 'info', 'Agent prompt');
  }

  /* --- Members ----------------------------------------------------------- */

  function memberRoles() { return ['viewer', 'operator', 'editor', 'admin']; }

  function workspaceOptions(selected) {
    const list = app.me && app.me.workspaces && app.me.workspaces.length
      ? app.me.workspaces
      : [{ id: activeWorkspace() ? activeWorkspace().id : 'local', name: 'Local workspace', role: 'admin' }];
    return list.map((workspace) => el('option', { value: workspace.id, selected: workspace.id === selected, text: workspace.name + ' · ' + workspace.id }));
  }

  function roleOptions(selected) {
    return memberRoles().map((role) => el('option', { value: role, selected: role === selected, text: roleLabel(role) }));
  }

  function normalizeMember(raw) {
    const m = raw || {};
    return {
      subject: String(m.subject || m.email || ''),
      email: m.email || m.subject || '',
      name: m.name || m.email || m.subject || 'Member',
      workspace: String(m.workspace || m.workspace_id || ''),
      role: String(m.role || 'viewer').toLowerCase(),
      source: m.source || 'manual',
    };
  }

  function renderMembersView(main) {
    if (!isAdmin()) {
      accessDenied(main, {
        title: 'Members are admin-only',
        message: 'You are signed in as ' + roleLabel() + ' on ' + (activeWorkspace() ? activeWorkspace().name : 'this workspace') + '. Membership changes require the admin role.',
      });
      return;
    }
    const view = el('div', { className: 'view' });
    view.appendChild(el('div', { className: 'view-head' },
      el('div', {},
        el('div', { className: 'view-title-row' }, el('h1', { className: 'view-title', text: 'Members' }),
          el('span', { className: 'badge badge-green', text: 'Workspace RBAC' })),
        el('div', { className: 'view-sub', text: 'Membership is per workspace and per subject. OIDC identities are matched by subject — usually the email address — and roles map to read, write, run, agent and admin capabilities.' })
      ),
      el('div', { className: 'view-actions' },
        el('button', { className: 'btn btn-ghost', type: 'button', onClick: () => loadMembers(app.epoch, true) }, icon('refresh'), 'Refresh')
      )
    ));

    const email = el('input', { className: 'input', type: 'email', placeholder: 'person@company.com', 'aria-label': 'Member email' });
    const subject = el('input', { className: 'input mono', placeholder: 'person@company.com', 'aria-label': 'Member subject' });
    const name = el('input', { className: 'input', placeholder: 'Full name', 'aria-label': 'Member name' });
    const workspace = el('select', { className: 'select', 'aria-label': 'Member workspace' }, workspaceOptions(activeWorkspace() ? activeWorkspace().id : ''));
    const role = el('select', { className: 'select', 'aria-label': 'Member role' }, roleOptions('viewer'));
    const errorBox = el('div', { className: 'form-error', hidden: true });
    let subjectAuto = true;
    subject.addEventListener('input', () => { subjectAuto = !subject.value.trim(); });
    email.addEventListener('input', () => {
      if (subjectAuto || !subject.value.trim()) {
        subject.value = email.value.trim();
        subjectAuto = true;
      }
    });
    const add = el('button', { className: 'btn btn-primary', type: 'button', onClick: async () => {
      errorBox.hidden = true;
      const record = {
        email: email.value.trim(),
        subject: (subject.value.trim() || email.value.trim()),
        name: name.value.trim() || email.value.trim(),
        workspace: workspace.value,
        role: role.value,
      };
      if (!record.email || !record.email.includes('@')) {
        errorBox.textContent = 'Enter a valid email address.';
        errorBox.hidden = false;
        return;
      }
      add.dataset.loading = 'true';
      try {
        await api('POST', '/api/platform/members', record);
        toast(record.email + ' added as ' + roleLabel(record.role), 'success', 'Member added');
        email.value = '';
        subject.value = '';
        name.value = '';
        subjectAuto = true;
        errorBox.hidden = true;
        await loadMembers(app.epoch, false);
      } catch (error) {
        if (await handlePlatformAuth(error)) return;
        errorBox.textContent = error.status === 403 ? 'Your role cannot change memberships.' : (error.message || 'Could not add member');
        errorBox.hidden = false;
      } finally {
        add.dataset.loading = 'false';
      }
    } }, icon('plus'), 'Add member');

    view.appendChild(el('div', { className: 'panel', style: { marginBottom: '12px' } },
      el('div', { className: 'panel-head' },
        el('div', { className: 'panel-title' }, icon('users'), el('span', { text: 'Add a membership' })),
        el('span', { className: 'field-hint', text: 'Subject defaults to email' })
      ),
      el('div', { className: 'panel-body' },
        el('div', { className: 'form-grid member-form-grid' },
          labeledField('Email', email, ''),
          labeledField('Subject', subject, ''),
          labeledField('Name', name, ''),
          labeledField('Workspace', workspace, ''),
          labeledField('Role', role, ''),
          add
        ),
        errorBox,
        el('div', { className: 'field-hint', style: { marginTop: '6px' }, text: 'Adding an existing subject/workspace pair updates its role and name. Admins can manage every workspace they belong to.' })
      )
    ));

    const host = el('div', { id: 'members-table' }, makeSkeleton(6));
    view.appendChild(host);
    main.appendChild(view);
    loadMembers(app.epoch, false);
  }

  async function loadMembers(epoch, manual) {
    const host = $('#members-table');
    if (!host) return;
    if (!app.platform.members) { clear(host); host.appendChild(makeSkeleton(6)); }
    try {
      const raw = await api('GET', '/api/platform/members');
      if (app.epoch !== epoch) return;
      const list = Array.isArray(raw) ? raw : (raw && (raw.members || raw.items)) || [];
      app.platform.members = list.map(normalizeMember);
      renderMembersTable(host, epoch);
      if (manual) toast('Members refreshed', 'success', 'Up to date');
    } catch (error) {
      if (app.epoch !== epoch) return;
      if (await handlePlatformAuth(error)) return;
      app.platform.membersError = error;
      if (error.status === 403) {
        clear(host);
        host.appendChild(el('div', { className: 'panel access-denied' },
          el('div', { className: 'access-denied-icon' }, icon('lock')),
          el('h2', { text: 'Administrator access required' }),
          el('p', { text: 'Membership changes require admin on this workspace. You are ' + roleLabel() + '.' })
        ));
        return;
      }
      platformError(host, 'Could not load members', error, () => loadMembers(epoch, false));
    }
  }

  function renderMembersTable(host, epoch) {
    clear(host);
    const members = (app.platform.members || []).slice().sort((a, b) =>
      (a.workspace + a.email).localeCompare(b.workspace + b.email));
    const panel = el('div', { className: 'panel' });
    panel.appendChild(el('div', { className: 'panel-head' },
      el('div', { className: 'panel-title' }, icon('users'), el('span', { text: 'Memberships' })),
      el('span', { className: 'field-hint', text: members.length + ' ' + plural(members.length, 'person', 'people') + ' · ' + new Set(members.map((m) => m.workspace)).size + ' workspaces' })
    ));
    if (!members.length) {
      panel.appendChild(emptyState('users', 'No members yet', 'Add the first membership above. In local mode the bootstrap admin is created automatically.'));
      host.appendChild(panel);
      return;
    }
    const wrap = el('div', { className: 'data-table-wrap', style: { border: '0', borderRadius: '0' } });
    const table = el('table', { className: 'data-table' });
    table.appendChild(el('thead', {}, el('tr', {},
      el('th', { text: 'Subject' }), el('th', { text: 'Name' }), el('th', { text: 'Workspace' }),
      el('th', { text: 'Role' }), el('th', { text: 'Source' }), el('th', { className: 'cell-actions', text: '' })
    )));
    const body = el('tbody');
    for (const member of members) {
      const select = el('select', {
        className: 'select', 'aria-label': 'Role for ' + member.email,
        onChange: (event) => updateMemberRole(member, event.target.value, epoch),
      }, roleOptions(member.role));
      body.appendChild(el('tr', {},
        el('td', { className: 'cell-mono' }, member.subject),
        el('td', {},
          el('div', { className: 'cell-strong', text: member.name }),
          member.email && member.email !== member.name ? el('div', { className: 'cell-muted', style: { fontSize: '10px' }, text: member.email }) : null
        ),
        el('td', {}, el('span', { className: 'chip chip-mono', text: member.workspace || '—' })),
        el('td', {}, select),
        el('td', { className: 'cell-muted', text: member.source }),
        el('td', { className: 'cell-actions' },
          el('button', {
            className: 'btn btn-sm btn-ghost btn-danger', type: 'button',
            'aria-label': 'Remove ' + member.email + ' from ' + member.workspace,
            onClick: () => removeMember(member, epoch),
          }, icon('trash'), 'Remove')
        )
      ));
    }
    table.appendChild(body);
    wrap.appendChild(table);
    panel.appendChild(wrap);
    host.appendChild(panel);
  }

  async function updateMemberRole(member, role, epoch) {
    if (!guardCapability('admin')) return;
    try {
      await api('POST', '/api/platform/members', {
        subject: member.subject, email: member.email, name: member.name,
        workspace: member.workspace, role,
      });
      toast(member.email + ' is now ' + roleLabel(role) + ' on ' + member.workspace, 'success', 'Member updated');
      await loadMembers(epoch, false);
    } catch (error) {
      if (await handlePlatformAuth(error)) return;
      permissionToast(error, 'Could not update member');
      await loadMembers(epoch, false);
    }
  }

  async function removeMember(member, epoch) {
    if (!guardCapability('admin')) return;
    const ok = await confirmAction({
      title: 'Remove ' + member.email + '?',
      message: 'Removes the membership on ' + member.workspace + '. The identity and other workspace memberships stay.',
      confirmLabel: 'Remove membership',
    });
    if (!ok) return;
    try {
      await api('DELETE', '/api/platform/members/' + encodeURIComponent(member.subject) + '/' + encodeURIComponent(member.workspace));
      toast('Membership removed', 'success', 'Member removed');
      await loadMembers(epoch, false);
    } catch (error) {
      if (await handlePlatformAuth(error)) return;
      permissionToast(error, 'Could not remove member');
    }
  }

  /* --- Jobs -------------------------------------------------------------- */

  function normalizeJob(raw) {
    const j = raw || {};
    return {
      id: String(j.id || ''),
      workspace: String(j.workspace || ''),
      kind: j.kind || 'job',
      payload: j.payload || {},
      status: String(j.status || 'queued').toLowerCase(),
      created_at: j.created_at || j.createdAt || 0,
      started_at: j.started_at || j.startedAt || null,
      finished_at: j.finished_at || j.finishedAt || null,
      attempts: Number(j.attempts) || 0,
      max_attempts: Number(j.max_attempts || j.maxAttempts) || 1,
      actor: j.actor || 'unknown',
      result: j.result != null ? j.result : null,
      error: j.error || null,
    };
  }

  function jobDuration(job) {
    const start = toMs(job.started_at);
    if (!start) return '—';
    const end = toMs(job.finished_at) || Date.now();
    return fmtMs(Math.max(0, end - start));
  }

  function renderJobsView(main) {
    const view = el('div', { className: 'view' });
    const active = activeWorkspace();
    view.appendChild(el('div', { className: 'view-head' },
      el('div', {},
        el('div', { className: 'view-title-row' }, el('h1', { className: 'view-title', text: 'Jobs' }),
          el('span', { className: 'badge badge-accent', text: 'Durable queue' })),
        el('div', { className: 'view-sub', text: 'Pipeline runs are queued in the workspace, claimed by the job worker, retried on failure and kept across restarts. Results and errors are stored on the job.' })
      ),
      el('div', { className: 'view-actions' },
        el('span', { className: 'chip chip-mono', text: active ? active.id : 'active workspace' }),
        el('button', { className: 'btn btn-ghost', type: 'button', onClick: () => loadJobs(app.epoch, true) }, icon('refresh'), 'Refresh')
      )
    ));
    const ro = readOnlyBanner('run');
    if (ro) view.appendChild(ro);

    const pipelines = app.state ? app.state.pipelines : [];
    const select = el('select', { className: 'select', 'aria-label': 'Pipeline to run', style: { maxWidth: '320px' } },
      pipelines.length
        ? pipelines.map((p) => el('option', { value: p.id, text: p.name }))
        : el('option', { value: '', text: 'No pipelines in this workspace' })
    );
    const runButton = el('button', { className: 'btn btn-primary', type: 'button', onClick: () => enqueuePipelineJob(select.value, app.epoch) }, icon('play'), 'Run pipeline');
    if (!pipelines.length || !canRun()) {
      runButton.disabled = true;
      runButton.title = !pipelines.length ? 'Create a pipeline first' : 'Requires operator role — you are ' + roleLabel();
    }
    view.appendChild(el('div', { className: 'panel', style: { marginBottom: '12px' } },
      el('div', { className: 'panel-head' },
        el('div', { className: 'panel-title' }, icon('play'), el('span', { text: 'Run a pipeline' })),
        el('span', { className: 'field-hint', text: 'queues kind: pipeline_run' })
      ),
      el('div', { className: 'panel-body' },
        el('div', { className: 'filter-bar' },
          select,
          runButton,
          el('span', { className: 'toolbar-spacer' }),
          el('span', { className: 'field-hint', text: 'Work runs in ' + (active ? active.name : 'the active workspace') + '.' })
        )
      )
    ));

    const host = el('div', { id: 'jobs-table' }, makeSkeleton(6));
    view.appendChild(host);
    main.appendChild(view);
    loadJobs(app.epoch, false);
  }

  async function loadJobs(epoch, manual) {
    const host = $('#jobs-table');
    if (!host) return;
    if (!app.platform.jobs) { clear(host); host.appendChild(makeSkeleton(6)); }
    const workspace = activeWorkspace() ? activeWorkspace().id : '';
    try {
      const raw = await api('GET', '/api/jobs?workspace=' + encodeURIComponent(workspace));
      if (app.epoch !== epoch) return;
      const list = Array.isArray(raw) ? raw : (raw && (raw.jobs || raw.items)) || [];
      app.platform.jobs = list.map(normalizeJob);
      app.platform.jobsError = null;
      renderJobsTable(host, epoch);
      updateChrome();
      if (manual) toast('Jobs refreshed', 'success', 'Up to date');
    } catch (error) {
      if (app.epoch !== epoch) return;
      if (await handlePlatformAuth(error)) return;
      app.platform.jobsError = error;
      if (error.status === 403) {
        clear(host);
        host.appendChild(el('div', { className: 'panel' },
          emptyState('lock', 'Jobs are not available to your role', 'The job queue requires read access on this workspace. You are ' + roleLabel() + '.')));
        return;
      }
      platformError(host, 'Could not load jobs', error, () => loadJobs(epoch, false));
    }
  }

  function renderJobsTable(host, epoch) {
    clear(host);
    const jobs = (app.platform.jobs || []).slice().sort((a, b) => toMs(b.created_at) - toMs(a.created_at));
    const counts = { queued: 0, running: 0, ok: 0, error: 0, cancelled: 0 };
    for (const job of jobs) if (counts[job.status] != null) counts[job.status]++;
    const panel = el('div', { className: 'panel' });
    panel.appendChild(el('div', { className: 'panel-head' },
      el('div', { className: 'panel-title' }, icon('activity'), el('span', { text: 'Job queue' })),
      el('div', { className: 'toolbar' },
        counts.running ? el('span', { className: 'chip chip-accent' }, counts.running + ' running') : null,
        counts.queued ? el('span', { className: 'chip chip-amber' }, counts.queued + ' queued') : null,
        el('span', { className: 'field-hint', text: jobs.length + ' recent' })
      )
    ));
    if (!jobs.length) {
      panel.appendChild(emptyState('activity', 'No jobs yet', 'Run a pipeline to enqueue the first durable job in this workspace.'));
      host.appendChild(panel);
      return;
    }
    const wrap = el('div', { className: 'data-table-wrap', style: { border: '0', borderRadius: '0' } });
    const table = el('table', { className: 'data-table' });
    table.appendChild(el('thead', {}, el('tr', {},
      el('th', { text: 'Status' }), el('th', { text: 'Job' }), el('th', { text: 'Actor' }),
      el('th', { text: 'Attempts' }), el('th', { text: 'Created' }), el('th', { text: 'Duration' }),
      el('th', { text: 'Result / error' }), el('th', { className: 'cell-actions', text: '' })
    )));
    const body = el('tbody');
    for (const job of jobs) {
      const detailText = job.error
        ? job.error
        : job.result != null ? jsonPreview(job.result, 120)
          : job.status === 'queued' ? 'Waiting for the job worker' : '—';
      const row = el('tr', { className: job.status === 'running' ? 'job-row-running' : '' },
        el('td', {}, statusChip(job.status)),
        el('td', {}, el('div', { className: 'job-kind' },
          el('b', { text: job.kind === 'pipeline_run' ? 'Pipeline run' : job.kind }),
          el('span', { text: job.payload && job.payload.pipeline_id ? job.payload.pipeline_id : job.id })
        )),
        el('td', { className: 'cell-mono' }, job.actor),
        el('td', { className: 'cell-nowrap' }, job.attempts + ' / ' + job.max_attempts),
        el('td', { className: 'cell-nowrap', title: fmtDateTime(job.created_at), text: relTime(job.created_at) }),
        el('td', { className: 'cell-nowrap', text: jobDuration(job) }),
        el('td', {}, el('div', { className: 'job-preview', title: detailText, text: detailText })),
        el('td', { className: 'cell-actions' },
          el('div', { className: 'job-actions' },
            (job.result != null || job.error) ? el('button', { className: 'btn btn-sm btn-ghost', type: 'button', onClick: () => showJobDetails(job) }, 'Details') : null,
            (job.status === 'queued' || job.status === 'running')
              ? el('button', { className: 'btn btn-sm btn-ghost btn-danger', type: 'button', disabled: !canRun(), title: canRun() ? 'Cancel this job' : 'Requires operator role', onClick: () => cancelJob(job, epoch) }, icon('stop'), 'Cancel')
              : null
          )
        )
      );
      body.appendChild(row);
    }
    table.appendChild(body);
    wrap.appendChild(table);
    panel.appendChild(wrap);
    host.appendChild(panel);
  }

  async function enqueuePipelineJob(pipelineId, epoch) {
    if (!guardCapability('run')) return;
    if (!pipelineId) { toast('Choose a pipeline to run.', 'info', 'No pipeline'); return; }
    try {
      const job = normalizeJob(await api('POST', '/api/jobs', { kind: 'pipeline_run', pipeline_id: pipelineId }));
      toast('Queued ' + job.id + ' for ' + pipelineId, 'success', 'Job queued');
      await loadJobs(epoch, false);
    } catch (error) {
      if (await handlePlatformAuth(error)) return;
      permissionToast(error, 'Could not queue pipeline run');
    }
  }

  async function cancelJob(job, epoch) {
    if (!guardCapability('run')) return;
    const ok = await confirmAction({
      title: 'Cancel ' + job.id + '?',
      message: 'A running job is marked cancelled. The worker may finish the current node before it stops.',
      confirmLabel: 'Cancel job',
    });
    if (!ok) return;
    try {
      await api('POST', '/api/jobs/' + encodeURIComponent(job.id) + '/cancel');
      toast(job.id + ' cancelled', 'success', 'Job cancelled');
      await loadJobs(epoch, false);
    } catch (error) {
      if (await handlePlatformAuth(error)) return;
      permissionToast(error, 'Could not cancel job');
    }
  }

  function showJobDetails(job) {
    const body = el('div', {});
    body.appendChild(el('dl', { className: 'job-detail-grid' },
      el('dt', { text: 'Job' }), el('dd', { className: 'mono', text: job.id }),
      el('dt', { text: 'Status' }), el('dd', {}, statusChip(job.status)),
      el('dt', { text: 'Workspace' }), el('dd', { text: job.workspace || '—' }),
      el('dt', { text: 'Actor' }), el('dd', { text: job.actor }),
      el('dt', { text: 'Created' }), el('dd', { text: fmtDateTime(job.created_at) + ' · ' + relTime(job.created_at) }),
      el('dt', { text: 'Started' }), el('dd', { text: job.started_at ? fmtDateTime(job.started_at) : 'not started' }),
      el('dt', { text: 'Finished' }), el('dd', { text: job.finished_at ? fmtDateTime(job.finished_at) : 'not finished' }),
      el('dt', { text: 'Attempts' }), el('dd', { text: job.attempts + ' of ' + job.max_attempts }),
      el('dt', { text: 'Payload' }), el('dd', { className: 'mono', text: jsonPreview(job.payload, 400) })
    ));
    if (job.error) {
      body.appendChild(el('div', { className: 'job-json' },
        el('div', { className: 'field-label', text: 'Error' }),
        el('pre', { className: 'mono-block', style: { color: '#ffb3bf' }, text: job.error })
      ));
    }
    if (job.result != null) {
      body.appendChild(el('div', { className: 'job-json' },
        el('div', { className: 'field-label', text: 'Result' }),
        el('pre', { className: 'mono-block', text: JSON.stringify(job.result, null, 2) })
      ));
    }
    let dialog;
    dialog = showDialog({ title: 'Job ' + job.id, subtitle: job.kind, body, wide: true, actions: [{ label: 'Close', className: 'btn-primary', onClick: () => dialog.close() }] });
  }

  /* --- Audit ------------------------------------------------------------- */

  function normalizeAudit(raw) {
    const a = raw || {};
    return {
      at: a.at || a.timestamp || a.time || 0,
      actor: a.actor || a.email || 'unknown',
      email: a.email || '',
      workspace: a.workspace || '',
      method: a.method || '',
      path: a.path || '',
      status: Number(a.status) || 0,
      action: a.action || '',
    };
  }

  function renderAuditView(main) {
    if (!isAdmin()) {
      accessDenied(main, {
        title: 'The audit log is admin-only',
        message: 'Audit entries contain every mutating request and auth event in the workspace. You are signed in as ' + roleLabel() + '.',
      });
      return;
    }
    const view = el('div', { className: 'view' });
    view.appendChild(el('div', { className: 'view-head' },
      el('div', {},
        el('div', { className: 'view-title-row' }, el('h1', { className: 'view-title', text: 'Audit log' }),
          el('span', { className: 'badge badge-amber', text: 'Append-only' })),
        el('div', { className: 'view-sub', text: 'Every mutating request, workspace switch, plugin action and auth event is appended to workspaces/<id>/audit.jsonl. Newest first, up to 200 entries.' })
      ),
      el('div', { className: 'view-actions' },
        el('button', { className: 'btn btn-ghost', type: 'button', onClick: () => loadAudit(app.epoch, true) }, icon('refresh'), 'Refresh')
      )
    ));
    const filter = el('input', { className: 'input', type: 'search', placeholder: 'Filter actor, action or path…', 'aria-label': 'Filter audit entries' });
    filter.addEventListener('input', debounce(() => {
      app.ui.auditFilter = filter.value;
      const host = $('#audit-table');
      if (host) renderAuditTable(host);
    }, 120));
    view.appendChild(el('div', { className: 'panel', style: { marginBottom: '12px' } },
      el('div', { className: 'panel-body' },
        el('div', { className: 'filter-bar' }, filter,
          el('span', { className: 'toolbar-spacer' }),
          el('span', { className: 'field-hint', text: 'Audit entries are written by the server; this view is read-only.' }))
      )
    ));
    const host = el('div', { id: 'audit-table' }, makeSkeleton(8));
    view.appendChild(host);
    main.appendChild(view);
    loadAudit(app.epoch, false);
  }

  async function loadAudit(epoch, manual) {
    const host = $('#audit-table');
    if (!host) return;
    if (!app.platform.audit) { clear(host); host.appendChild(makeSkeleton(8)); }
    try {
      const raw = await api('GET', '/api/platform/audit?limit=200');
      if (app.epoch !== epoch) return;
      const list = Array.isArray(raw) ? raw : (raw && (raw.events || raw.audit || raw.items)) || [];
      app.platform.audit = list.map(normalizeAudit);
      renderAuditTable(host);
      if (manual) toast('Audit log refreshed', 'success', 'Up to date');
    } catch (error) {
      if (app.epoch !== epoch) return;
      if (await handlePlatformAuth(error)) return;
      app.platform.auditError = error;
      if (error.status === 403) {
        clear(host);
        host.appendChild(el('div', { className: 'panel access-denied' },
          el('div', { className: 'access-denied-icon' }, icon('lock')),
          el('h2', { text: 'Administrator access required' }),
          el('p', { text: 'The audit log is restricted to workspace admins. You are ' + roleLabel() + '.' })
        ));
        return;
      }
      platformError(host, 'Could not load the audit log', error, () => loadAudit(epoch, false));
    }
  }

  function renderAuditTable(host) {
    clear(host);
    const filter = String(app.ui.auditFilter || '').trim().toLowerCase();
    const entries = (app.platform.audit || [])
      .slice()
      .sort((a, b) => toMs(b.at) - toMs(a.at))
      .filter((entry) => !filter || (entry.actor + ' ' + entry.email + ' ' + entry.action + ' ' + entry.path + ' ' + entry.workspace + ' ' + entry.method).toLowerCase().includes(filter));
    const panel = el('div', { className: 'panel' });
    panel.appendChild(el('div', { className: 'panel-head' },
      el('div', { className: 'panel-title' }, icon('shield'), el('span', { text: 'Recorded events' })),
      el('span', { className: 'field-hint', text: entries.length + (filter ? ' matching' : ' entries') + ' · newest first' })
    ));
    if (!entries.length) {
      panel.appendChild(emptyState('shield', filter ? 'No matching audit entries' : 'No audit entries yet', filter ? 'Clear the filter to see all recorded events.' : 'Mutations and auth events will appear here as the workspace is used.'));
      host.appendChild(panel);
      return;
    }
    const wrap = el('div', { className: 'data-table-wrap', style: { border: '0', borderRadius: '0' } });
    const table = el('table', { className: 'data-table' });
    table.appendChild(el('thead', {}, el('tr', {},
      el('th', { text: 'When' }), el('th', { text: 'Actor' }), el('th', { text: 'Workspace' }),
      el('th', { text: 'Action' }), el('th', { text: 'Request' }), el('th', { text: 'Status' })
    )));
    const body = el('tbody');
    for (const entry of entries) {
      body.appendChild(el('tr', {},
        el('td', { className: 'cell-nowrap', title: fmtDateTime(entry.at), text: relTime(entry.at) }),
        el('td', {},
          el('div', { className: 'cell-strong', text: entry.actor }),
          entry.email && entry.email !== entry.actor ? el('div', { className: 'cell-muted', style: { fontSize: '10px' }, text: entry.email }) : null
        ),
        el('td', {}, el('span', { className: 'chip chip-mono', text: entry.workspace || '—' })),
        el('td', {}, el('span', { className: 'chip chip-accent', text: entry.action || 'event' })),
        el('td', { className: 'cell-mono' }, (entry.method ? entry.method + ' ' : '') + entry.path),
        el('td', {}, httpStatusChip(entry.status))
      ));
    }
    table.appendChild(body);
    wrap.appendChild(table);
    panel.appendChild(wrap);
    host.appendChild(panel);
  }

  /* --- Lineage ----------------------------------------------------------- */

  function appendLineagePanel(view) {
    const panel = el('div', { className: 'panel lineage-panel', id: 'lineage-panel' });
    panel.appendChild(el('div', { className: 'panel-head' },
      el('div', { className: 'panel-title' }, icon('lineage'), el('span', { text: 'Table lineage' })),
      el('div', { className: 'toolbar' },
        el('span', { className: 'field-hint', id: 'lineage-count', text: 'loading…' }),
        el('button', { className: 'icon-btn', type: 'button', 'aria-label': 'Refresh lineage', title: 'Refresh lineage', onClick: () => loadLineage(app.epoch) }, icon('refresh'))
      )
    ));
    const body = el('div', { id: 'lineage-body' }, el('div', { className: 'lineage-empty', text: 'Reading lineage from pipeline sinks…' }));
    panel.appendChild(body);
    view.appendChild(panel);
  }

  async function loadLineage(epoch) {
    const body = $('#lineage-body');
    if (!body) return;
    try {
      const raw = await api('GET', '/api/lineage');
      if (app.epoch !== epoch) return;
      const data = raw || {};
      const tables = (data.tables || []).map((t) => typeof t === 'string' ? t : ((t.database ? t.database + '.' : '') + (t.name || '')));
      const edges = (data.edges || []).map((edge) => ({
        from: edge.from || edge.source || '', to: edge.to || edge.target || '', pipeline: edge.pipeline || edge.pipeline_name || '',
      })).filter((edge) => edge.from && edge.to);
      app.platform.lineage = { tables, edges };
      const count = $('#lineage-count');
      if (count) count.textContent = edges.length + ' ' + plural(edges.length, 'edge') + ' · ' + tables.length + ' tables';
      clear(body);
      if (!edges.length) {
        body.appendChild(el('div', { className: 'lineage-empty', text: 'No sink lineage yet. Run a pipeline with a sink table to populate this panel.' }));
        return;
      }
      const grid = el('div', { className: 'lineage-grid' });
      for (const edge of edges) {
        grid.appendChild(el('div', { className: 'lineage-edge' },
          icon('table'),
          el('div', { className: 'lineage-flow' },
            el('div', { className: 'lineage-nodes' },
              el('span', { text: edge.from, title: edge.from }),
              el('span', { className: 'arrow', text: '→' }),
              el('span', { text: edge.to, title: edge.to })
            ),
            el('div', { className: 'lineage-pipe', text: edge.pipeline || 'pipeline' })
          )
        ));
      }
      body.appendChild(grid);
    } catch (error) {
      if (app.epoch !== epoch) return;
      const count = $('#lineage-count');
      if (count) count.textContent = 'unavailable';
      if (error.status === 401) { await showLogin('Your session expired. Sign in to continue.'); return; }
      clear(body);
      body.appendChild(el('div', { className: 'lineage-empty', text: 'Lineage endpoint unavailable · ' + (error.message || error.status) }));
    }
  }


  /* ======================================================================
     Section 16 — auth flow, session chrome and boot helpers
     ====================================================================== */

  let shellReady = false;

  function loginVisible() {
    const root = $('#login-root');
    return !!(root && !root.hidden);
  }

  function hideLogin() {
    const root = $('#login-root');
    const shell = $('#app');
    if (root) { root.hidden = true; clear(root); }
    if (shell) shell.hidden = false;
  }

  function beginProviderLogin(provider) {
    if (!provider) return;
    if (API.mode === 'mock') {
      mockSignIn(provider.label);
      return;
    }
    const next = location.hash || '#/home';
    const url = '/auth/login?provider=' + encodeURIComponent(provider.id) + '&next=' + encodeURIComponent(next);
    location.assign(url);
  }

  async function mockSignIn(label) {
    if (API.mock) API.mock.signedIn = true;
    hideLogin();
    try {
      await boot();
      toast('Signed in as Local operator', 'success', label ? label + ' · simulated' : 'Welcome');
    } catch (error) {
      toast(error.message || 'Sign-in failed', 'error', 'Sign-in');
    }
  }

  async function fetchProviders() {
    try {
      const raw = await api('GET', '/api/auth/providers');
      const list = Array.isArray(raw) ? raw : (raw && (raw.providers || raw.items)) || [];
      return list.map(normalizeProviderInfo).filter(Boolean);
    } catch (error) {
      return { error: error };
    }
  }

  async function showLogin(message) {
    app.me = null;
    app.state = null;
    updateSessionChrome();
    clearSessionMenu();
    document.title = 'GraphCraft Studio · Sign in';
    const shell = $('#app');
    const root = $('#login-root');
    if (shell) shell.hidden = true;
    if (!root) return;
    root.hidden = false;
    clear(root);
    root.appendChild(el('div', { className: 'boot-splash' }, el('span', { className: 'boot-mark', 'aria-hidden': 'true' }), el('p', { text: 'Checking identity…' })));
    const providers = await fetchProviders();
    renderLogin(root, {
      providers: Array.isArray(providers) ? providers : [],
      error: !Array.isArray(providers) && providers.error ? (providers.error.message || String(providers.error)) : '',
      notice: message || '',
    });
  }

  function loginMark(gradientId) {
    const gid = gradientId || 'loginGrad';
    return svgEl('svg', { class: 'login-mark', viewBox: '0 0 32 32', 'aria-hidden': 'true' },
      svgEl('defs', {},
        svgEl('linearGradient', { id: gid, x1: '0', y1: '0', x2: '1', y2: '1' },
          svgEl('stop', { offset: '0', 'stop-color': '#4cc9f0' }),
          svgEl('stop', { offset: '1', 'stop-color': '#7c5cff' })
        )
      ),
      svgEl('rect', { x: '1', y: '1', width: '30', height: '30', rx: '8', fill: 'url(#' + gid + ')', opacity: '.16' }),
      svgEl('rect', { x: '1.5', y: '1.5', width: '29', height: '29', rx: '7.5', fill: 'none', stroke: 'url(#' + gid + ')', 'stroke-opacity': '.55' }),
      svgEl('path', { d: 'M10.5 11.5 16 8l5.5 3.5v7L16 22l-5.5-3.5v-7z', fill: 'none', stroke: 'url(#' + gid + ')', 'stroke-width': '1.6' }),
      svgEl('circle', { cx: '16', cy: '8', r: '2.1', fill: '#4cc9f0' }),
      svgEl('circle', { cx: '10.5', cy: '18.5', r: '2.1', fill: '#7c5cff' }),
      svgEl('circle', { cx: '21.5', cy: '18.5', r: '2.1', fill: '#e6edf5' })
    );
  }

  function renderLogin(root, options) {
    clear(root);
    const opts = options || {};
    const providers = opts.providers || [];
    const mode = API.mode === 'mock' ? 'local' : 'server';
    const visual = el('div', { className: 'login-visual' },
      el('div', { className: 'login-grid', 'aria-hidden': 'true' }),
      el('div', { className: 'login-orb', 'aria-hidden': 'true' }),
      el('div', { className: 'login-brand' },
        loginMark('loginGradHero'),
        el('div', { className: 'login-brand-copy' },
          el('div', { className: 'login-brand-name', text: 'GraphCraft' }),
          el('div', { className: 'login-brand-sub', text: 'Studio · internal platform' })
        )
      ),
      el('div', { className: 'login-hero' },
        el('span', { className: 'login-kicker' }, icon('shield'), 'Identity · RBAC · audit'),
        el('h1', {}, 'The lakehouse your agents can ', el('em', { text: 'build in.' })),
        el('p', { text: 'Delta tables, live streams, editable pipelines, SVG reports and an agent that reads the same workspace — now behind real identity, durable jobs and inspectable plugins.' })
      ),
      el('div', { className: 'login-points' },
        loginPoint('users', 'Workspace-scoped roles', 'Admin, editor, operator and viewer memberships. Admin tools stay out of reach for everyone else.'),
        loginPoint('activity', 'Durable jobs', 'Pipeline runs queue, retry and survive a restart. Every mutation lands in the workspace audit log.'),
        loginPoint('plug', 'Plugins are just code', 'Agent-built connectors run as local JSON-RPC processes with declared, audited capabilities.')
      ),
      el('div', { className: 'login-visual-foot' },
        el('span', { text: 'Local-first' }), el('span', { className: 'dotsep' }),
        el('span', { text: 'No telemetry' }), el('span', { className: 'dotsep' }),
        el('span', { text: 'Your keys stay on this machine' })
      )
    );

    const providerList = el('div', { className: 'provider-list' });
    if (providers.length) {
      for (const provider of providers) {
        providerList.appendChild(el('button', {
          className: 'provider-btn', type: 'button',
          onClick: () => beginProviderLogin(provider),
          'aria-label': 'Sign in with ' + provider.label,
        },
          el('span', { className: 'provider-glyph' }, icon(provider.kind === 'google' ? 'globe' : 'key')),
          el('span', { className: 'provider-copy' },
            el('span', { className: 'provider-name', text: provider.label }),
            el('span', { className: 'provider-meta', text: provider.kind + (provider.issuer ? ' · ' + provider.issuer : '') })
          ),
          icon('arrow-right')
        ));
      }
    } else {
      providerList.appendChild(el('div', { className: 'login-empty-providers', text: 'No identity providers are configured on this server. An administrator can add one to platform.json, or use local mode below.' }));
    }

    const localActions = el('div', { className: 'login-local-actions' },
      API.mode === 'mock'
        ? el('button', { className: 'btn btn-primary btn-sm', type: 'button', onClick: () => mockSignIn('Local mode') }, icon('arrow-right'), 'Continue as Local operator')
        : el('button', { className: 'btn btn-sm', type: 'button', onClick: () => location.reload() }, icon('refresh'), 'Reload')
    );

    const card = el('div', { className: 'login-card' },
      el('div', { className: 'login-card-brand' },
        loginMark('loginGradCard'),
        el('span', { className: 'login-badge' }, el('span', { className: 'live-dot' }), mode === 'mock' ? 'Offline demo' : (providers.length ? 'Single sign-on' : 'Local mode'))
      ),
      el('h1', { className: 'login-title', text: 'Sign in' }),
      el('div', { className: 'login-sub', text: providers.length ? 'Continue to your GraphCraft workspace with a configured identity provider.' : 'Open your GraphCraft workspace.' }),
      el('div', { className: 'login-section-label', text: 'Continue with' }),
      providerList,
      providers.length ? null : el('div', { className: 'login-divider' }, 'local operator'),
      providers.length ? null : el('div', { className: 'login-local-note' },
        icon('shield'),
        el('div', {},
          el('strong', { text: mode === 'mock' ? 'Demo build · local mode. ' : 'Local mode. ' }),
          mode === 'mock'
            ? 'Sign-in is simulated in this offline build. No provider is contacted and nothing leaves this machine.'
            : 'When no OIDC provider is active, every request is authenticated as the local operator with admin access on all workspaces.',
          localActions
        )
      ),
      opts.notice ? el('div', { className: 'login-empty-providers', style: { marginTop: '12px' }, text: opts.notice }) : null,
      opts.error ? el('div', { className: 'login-error' }, icon('alert'), el('div', { text: opts.error })) : null,
      el('div', { className: 'login-foot' },
        el('span', {}, icon('lock'), 'HttpOnly · SameSite=Lax'),
        el('span', {}, icon('globe'), 'No telemetry')
      )
    );

    root.appendChild(el('div', { className: 'login-shell' }, visual, el('div', { className: 'login-panel' }, card)));
  }

  function loginPoint(iconName, title, text) {
    return el('div', { className: 'login-point' },
      el('span', { className: 'login-point-icon' }, icon(iconName)),
      el('div', {}, el('strong', { text: title }), text)
    );
  }

  function clearSessionMenu() {
    const existing = $('.session-menu');
    if (existing) existing.remove();
    $$('#workspace-switch, #user-chip').forEach((node) => node.setAttribute('aria-expanded', 'false'));
  }

  function openSessionMenu(anchor, build) {
    const existing = $('.session-menu');
    const wasOpen = !!existing;
    clearSessionMenu();
    if (wasOpen) return null;
    const menu = el('div', { className: 'menu session-menu', role: 'menu' });
    build(menu);
    document.body.appendChild(menu);
    const rect = anchor.getBoundingClientRect();
    const width = menu.offsetWidth || 260;
    menu.style.left = Math.max(8, Math.min(rect.right - width, window.innerWidth - width - 12)) + 'px';
    menu.style.top = Math.max(8, Math.min(rect.bottom + 6, window.innerHeight - menu.offsetHeight - 12)) + 'px';
    anchor.setAttribute('aria-expanded', 'true');
    const close = () => {
      menu.remove();
      anchor.setAttribute('aria-expanded', 'false');
      document.removeEventListener('pointerdown', outside, true);
      document.removeEventListener('keydown', onKey);
    };
    const outside = (event) => {
      if (menu.contains(event.target) || anchor.contains(event.target)) return;
      close();
    };
    const onKey = (event) => { if (event.key === 'Escape') close(); };
    setTimeout(() => {
      document.addEventListener('pointerdown', outside, true);
      document.addEventListener('keydown', onKey);
      const first = $('.menu-item', menu);
      if (first) first.focus();
    }, 0);
    return { menu, close };
  }

  function openWorkspaceMenu(anchor) {
    if (!app.me) return;
    openSessionMenu(anchor, (menu) => {
      const active = activeWorkspace();
      menu.appendChild(el('div', { className: 'menu-label', text: 'Switch workspace' }));
      for (const workspace of app.me.workspaces || []) {
        const current = active && workspace.id === active.id;
        menu.appendChild(el('button', {
          className: 'menu-item' + (current ? ' current' : ''),
          type: 'button', role: 'menuitem',
          onClick: () => { clearSessionMenu(); if (!current) selectWorkspace(workspace.id); },
        },
          icon(current ? 'check' : 'database'),
          el('span', { text: workspace.name }),
          el('span', { className: 'role-pill', text: roleLabel(workspace.role) })
        ));
      }
      if (isAdmin()) {
        menu.appendChild(el('div', { className: 'menu-sep' }));
        menu.appendChild(el('button', {
          className: 'menu-item', type: 'button', role: 'menuitem',
          onClick: () => { clearSessionMenu(); createWorkspaceDialog(); },
        }, icon('plus'), 'New workspace'));
      }
      menu.appendChild(el('div', { className: 'menu-sep' }));
      menu.appendChild(el('div', { className: 'menu-note', text: 'Switching changes gc_workspace and reloads the workspace state. Your role can differ per workspace.' }));
    });
  }

  function createWorkspaceDialog() {
    const idInput = el('input', { className: 'input mono', placeholder: 'finance', 'aria-label': 'Workspace id' });
    const nameInput = el('input', { className: 'input', placeholder: 'Finance', 'aria-label': 'Workspace name' });
    const body = el('div', { className: 'form-grid' },
      labeledField('Workspace id', idInput, 'Lowercase letters, digits, - and _. Used in paths and URLs.'),
      labeledField('Display name', nameInput, 'Shown in the workspace switcher.')
    );
    const dialog = showDialog({
      title: 'New workspace',
      subtitle: 'Creates a separate lakehouse, streams, pipelines, reports and audit log under workspaces/<id>.',
      body,
      note: 'You become the workspace admin.',
      actions: [
        { label: 'Cancel', className: 'btn-ghost', onClick: () => dialog.close() },
        {
          label: 'Create workspace', className: 'btn-primary',
          onClick: async () => {
            const id = idInput.value.trim().toLowerCase();
            const name = nameInput.value.trim() || id;
            if (!/^[a-z0-9][a-z0-9_-]{0,63}$/.test(id)) {
              toast('Use a lowercase id matching [a-z0-9][a-z0-9_-]{0,63}.', 'error', 'Workspace id');
              return;
            }
            try {
              await api('POST', '/api/platform/workspaces', { id, name });
              dialog.close();
              const me = await api('GET', '/api/auth/me');
              app.me = normalizeMe(me);
              resetPlatformCache();
              await selectWorkspace(id);
              toast('Created ' + name, 'success', 'Workspace');
            } catch (error) {
              permissionToast(error, 'Could not create workspace');
            }
          },
        },
      ],
    });
  }

  function openUserMenu(anchor) {
    if (!app.me) return;
    openSessionMenu(anchor, (menu) => {
      const user = app.me.user || {};
      const local = app.me.auth.mode === 'local';
      menu.appendChild(el('div', { className: 'menu-user' },
        el('div', { className: 'menu-user-name', text: local ? 'Local operator' : (user.name || 'Signed in') }),
        el('div', { className: 'menu-user-mail', text: local ? 'local mode · admin on this workspace' : user.email }),
        el('div', { className: 'menu-note', text: 'Role: ' + roleLabel() + (app.me.auth.mode ? ' · ' + app.me.auth.mode : '') })
      ));
      menu.appendChild(el('button', {
        className: 'menu-item', type: 'button', role: 'menuitem',
        onClick: () => { clearSessionMenu(); refreshWorkspace(true); },
      }, icon('refresh'), 'Refresh workspace state'));
      if (isAdmin()) {
        menu.appendChild(el('button', {
          className: 'menu-item', type: 'button', role: 'menuitem',
          onClick: async () => {
            clearSessionMenu();
            try {
              const result = await api('POST', '/api/platform/backup');
              toast(result.path || 'Backup written', 'success', 'Workspace backup');
            } catch (error) { permissionToast(error, 'Backup failed'); }
          },
        }, icon('database'), 'Back up workspace'));
      }
      menu.appendChild(el('div', { className: 'menu-sep' }));
      menu.appendChild(el('button', {
        className: 'menu-item danger', type: 'button', role: 'menuitem',
        onClick: () => { clearSessionMenu(); logout(); },
      }, icon('logout'), 'Sign out'));
    });
  }

  async function selectWorkspace(id) {
    if (!app.me) return;
    const target = (app.me.workspaces || []).find((workspace) => workspace.id === id);
    if (!target) return;
    try {
      await api('POST', '/api/platform/select-workspace', { workspace: id });
      try {
        const me = await api('GET', '/api/auth/me');
        app.me = normalizeMe(me);
        app.providers = app.me.auth.providers;
      } catch (error) {
        if (error.status === 401) { await showLogin('Your session expired. Sign in again.'); return; }
        if (app.me && app.me.active) app.me.active = target;
      }
      resetPlatformCache();
      if (API.mode === 'mock' && API.mock) API.mock.activeWorkspaceId = id;
      await refreshWorkspace(false);
      route();
      toast('Switched to ' + target.name + ' · ' + roleLabel(target.role), 'success', 'Workspace');
    } catch (error) {
      permissionToast(error, 'Could not switch workspace');
    }
  }

  async function logout() {
    try { await api('POST', '/auth/logout'); } catch (error) { /* clear locally anyway */ }
    if (API.mode === 'mock' && API.mock) {
      API.mock.signedIn = false;
      API.mock.forceLogin = true;
    }
    app.me = null;
    app.state = null;
    app.chat.messages = [];
    app.chat.running = false;
    clearTimeout(app.chat.timer);
    app.chat.timer = null;
    stopStreamPolling();
    renderAllChats(true);
    resetPlatformCache();
    await showLogin('You have been signed out.');
  }

  function resetPlatformCache() {
    app.platform.plugins = null;
    app.platform.pluginsError = null;
    app.platform.members = null;
    app.platform.membersError = null;
    app.platform.jobs = null;
    app.platform.jobsError = null;
    app.platform.audit = null;
    app.platform.auditError = null;
    app.platform.lineage = null;
    app.platform.lineageError = null;
  }

  async function ensureAuth() {
    const raw = await api('GET', '/api/auth/me');
    app.me = normalizeMe(raw);
    app.providers = app.me.auth.providers || [];
    app.authError = '';
    hideLogin();
    updateChrome();
    return app.me;
  }

  function legacySession() {
    app.me = normalizeMe({
      user: { subject: 'local', email: 'local@graphcraft', name: 'Local operator' },
      workspaces: [{ id: 'local', name: 'Local workspace', role: 'admin' }],
      active: { id: 'local', name: 'Local workspace', role: 'admin' },
      auth: { mode: 'local', providers: [] },
    });
    updateChrome();
  }

  async function loadWorkspace() {
    const raw = await api('GET', '/api/state');
    app.state = normalizeState(raw);
    updateChrome();
    if (!location.hash) {
      try { history.replaceState(null, '', '#/home'); } catch { location.hash = '#/home'; }
    }
    route();
  }

  function startupError(error) {
    const main = $('#main');
    if (!main) return;
    clear(main);
    main.appendChild(el('div', { className: 'view' },
      emptyState('alert', 'Could not open the workspace', error.message || String(error),
        el('div', { className: 'toolbar', style: { justifyContent: 'center' } },
          el('button', { className: 'btn', type: 'button', onClick: () => boot() }, icon('refresh'), 'Retry'),
          el('button', { className: 'btn btn-ghost', type: 'button', onClick: () => startMockWorkspace('Switched to mock data.') }, icon('lake'), 'Use mock data')
        ))
    ));
    toast(error.message || 'Workspace initialization failed', 'error', 'Startup');
  }

  async function boot() {
    if (!shellReady) {
      initShell();
      shellReady = true;
    }
    if (!window.__gcRouterBound) {
      window.__gcRouterBound = true;
      window.addEventListener('hashchange', route);
      window.addEventListener('beforeunload', () => {
        stopStreamPolling();
        clearTimeout(app.chat.timer);
      });
    }
    const params = new URLSearchParams(location.search);
    if ((location.protocol === 'file:' || params.get('mock') === '1') && !API.mock) {
      API.mode = 'mock';
      API.mock = new MockServer({ forceLogin: params.get('login') === '1', role: params.get('role') || '' });
      updateStatusMode(true);
    }
    let stage = 'auth';
    try {
      await ensureAuth();
      stage = 'workspace';
      await loadWorkspace();
    } catch (error) {
      if (error && error.status === 401) {
        await showLogin(location.hash && location.hash !== '#/home' ? 'Sign in to continue to ' + (location.hash || '').replace(/^#\/?/, '') + '.' : '');
        return;
      }
      if (error && error.status === 404 && stage === 'auth') {
        // Older Studio builds have no auth endpoint. Keep their workspace if it exists.
        legacySession();
        try {
          await loadWorkspace();
          return;
        } catch (stateError) {
          if (!(stateError && stateError.status === 404)) { startupError(stateError); return; }
        }
      }
      if (error && error.status === 404) {
        await startMockWorkspace('Studio API was not found — opened mock data. ' + (error.message || ''));
        return;
      }
      startupError(error);
    }
  }

  async function startMockWorkspace(reason) {
    API.mode = 'mock';
    if (!API.mock) API.mock = new MockServer();
    updateStatusMode(true);
    resetPlatformCache();
    try {
      const me = API.mock.authMe();
      app.me = normalizeMe(me);
      app.providers = app.me.auth.providers;
    } catch (error) { legacySession(); }
    try {
      app.state = normalizeState(API.mock.state());
    } catch (error) {
      startupError(error);
      return;
    }
    updateChrome();
    if (!location.hash) {
      try { history.replaceState(null, '', '#/home'); } catch { location.hash = '#/home'; }
    }
    route();
    if (reason) toast(reason, 'info', 'Mock mode');
  }

  boot();
})();
