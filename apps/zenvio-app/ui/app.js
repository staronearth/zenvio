// Zenvio（静使）Frontend Controller
// Automatically bridges Tauri v2 IPC (window.__TAURI__.core.invoke) and HTTP REST API (zenvio-server).

const state = {
  currentEmployeeId: "emp_lin",
  activeTab: "inbox",
  workspace: null,
  colleaguePendingCounts: {},
  connectionMode: { mode: "embedded_core", server_url: null, model_provider: "local-deterministic" },
};

const isTauri = () => Boolean(window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke);

async function tauriInvoke(cmd, args = {}) {
  return window.__TAURI__.core.invoke(cmd, args);
}

async function httpRequest(method, path, body) {
  const opts = { method, headers: {} };
  if (body !== undefined) {
    opts.headers["Content-Type"] = "application/json";
    opts.body = JSON.stringify(body);
  }
  const resp = await fetch(path, opts);
  const text = await resp.text();
  if (!resp.ok) {
    let msg = text;
    try {
      const parsed = JSON.parse(text);
      msg = parsed.error || text;
    } catch (_) {}
    throw new Error(msg || `HTTP ${resp.status}`);
  }
  return text ? JSON.parse(text) : null;
}

const api = {
  async getConnectionMode() {
    if (isTauri()) return tauriInvoke("get_connection_mode");
    const health = await httpRequest("GET", "/api/health");
    return {
      mode: "http_server",
      server_url: window.location.origin,
      model_provider: health.model_provider || "local-deterministic",
    };
  },
  async setServerUrl(serverUrl) {
    if (isTauri()) return tauriInvoke("set_server_url", { serverUrl: serverUrl || null });
    throw new Error("浏览器直连模式下已连接到当前 zenvio-server");
  },
  async getWorkspace(employeeId) {
    if (isTauri()) return tauriInvoke("get_workspace_view", { employeeId });
    return httpRequest("GET", `/api/workspace/${encodeURIComponent(employeeId)}`);
  },
  async executeCommand(actorEmployeeId, instruction) {
    const input = { actor_employee_id: actorEmployeeId, instruction };
    if (isTauri()) return tauriInvoke("execute_agent_command", { input });
    return httpRequest("POST", "/api/intents/command", input);
  },
  async coordinateMeeting(input) {
    if (isTauri()) return tauriInvoke("coordinate_meeting", { input });
    return httpRequest("POST", "/api/intents/meeting", input);
  },
  async inquireCrossDept(input) {
    if (isTauri()) return tauriInvoke("inquire_cross_dept", { input });
    return httpRequest("POST", "/api/intents/inquiry", input);
  },
  async resolveDecision(input) {
    if (isTauri()) return tauriInvoke("resolve_decision", { input });
    return httpRequest("POST", `/api/decisions/${encodeURIComponent(input.decision_card_id)}/resolve`, {
      actor_employee_id: input.actor_employee_id,
      action: input.action,
      reply: input.reply,
    });
  },
  async addInlineNote(actorEmployeeId, matterId, content) {
    const input = { actor_employee_id: actorEmployeeId, matter_id: matterId, content };
    if (isTauri()) return tauriInvoke("add_inline_note", { input });
    return httpRequest("POST", `/api/matters/${encodeURIComponent(matterId)}/notes`, {
      actor_employee_id: actorEmployeeId,
      content,
    });
  },
  async toggleActionItem(actorEmployeeId, matterId, actionItemId) {
    if (isTauri()) {
      return tauriInvoke("toggle_action_item", {
        actorEmployeeId,
        matterId,
        actionItemId,
      });
    }
    return httpRequest(
      "POST",
      `/api/matters/${encodeURIComponent(matterId)}/actions/${encodeURIComponent(actionItemId)}/toggle`,
      { actor_employee_id: actorEmployeeId }
    );
  },
  async updatePolicy(policy) {
    if (isTauri()) return tauriInvoke("update_policy", { policy });
    return httpRequest("PUT", `/api/policies/${encodeURIComponent(policy.employee_id)}`, policy);
  },
  async addKnowledgeDoc(input) {
    if (isTauri()) return tauriInvoke("add_knowledge_doc", { input });
    return httpRequest("POST", "/api/knowledge", input);
  },
  async addCalendarEvent(input) {
    if (isTauri()) return tauriInvoke("add_calendar_event", { input });
    return httpRequest("POST", "/api/calendar", input);
  },
  async resetDemo() {
    if (isTauri()) return tauriInvoke("reset_demo_data");
    return httpRequest("POST", "/api/demo/reset", {});
  },
};

function escapeHtml(str) {
  return String(str ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function formatCnDateTime(iso) {
  if (!iso) return "";
  const d = new Date(iso);
  const cn = new Date(d.getTime() + 8 * 3600 * 1000);
  const y = cn.getUTCFullYear();
  const m = String(cn.getUTCMonth() + 1).padStart(2, "0");
  const day = String(cn.getUTCDate()).padStart(2, "0");
  const hh = String(cn.getUTCHours()).padStart(2, "0");
  const mm = String(cn.getUTCMinutes()).padStart(2, "0");
  return `${y}-${m}-${day} ${hh}:${mm}`;
}

function formatSlotCn(slot) {
  if (!slot) return "";
  const s = formatCnDateTime(slot.start);
  const e = formatCnDateTime(slot.end).slice(11);
  return `${s} - ${e} (UTC+8)`;
}

function levelBadge(level) {
  const map = {
    org_public: ["组织公开", "badge-jade"],
    department: ["部门受权", "badge-blue"],
    personal: ["员工个人", "badge-amber"],
    sensitive: ["敏感机密", "badge-red"],
  };
  const [label, cls] = map[level] || [level, "badge-slate"];
  return `<span class="badge ${cls}">${label}</span>`;
}

function matterStatusBadge(status) {
  const map = {
    open: ["已发起", "badge-slate"],
    negotiating: ["Agent 协商中", "badge-blue"],
    waiting_human_decision: ["待人类决策", "badge-amber"],
    confirmed: ["已锁定确认", "badge-jade"],
    completed: ["已完成", "badge-jade"],
    cancelled: ["已取消", "badge-red"],
  };
  const [label, cls] = map[status] || [status, "badge-slate"];
  return `<span class="badge ${cls}">${label}</span>`;
}

function envelopeStatusBadge(status) {
  const map = {
    auto_replied: ["Agent 自动答复", "badge-jade"],
    completed: ["已完成", "badge-jade"],
    escalated_to_human: ["已转决策收件箱", "badge-amber"],
    approved: ["人类已批准", "badge-blue"],
    rejected: ["人类已拒绝", "badge-red"],
    dispatched: ["已派发", "badge-slate"],
  };
  const [label, cls] = map[status] || [status, "badge-slate"];
  return `<span class="badge ${cls}">${label}</span>`;
}

function auditKindLabel(kind) {
  const map = {
    envelope_dispatched: "派发 A2A 信封",
    auto_reply_executed: "Agent 静默自动回复",
    escalated_to_decision_inbox: "升级至决策收件箱",
    decision_resolved: "人类决策完成",
    calendar_slot_booked: "自动锁定日程",
    knowledge_accessed: "检索受权知识库",
    permission_denied: "权限边界拦截",
    inline_note_added: "行内人工备注",
    policy_updated: "更新授权策略",
    matter_completed: "事项汇总完成",
    follow_up_created: "生成跟进行动项",
  };
  return map[kind] || kind;
}

let toastTimer = null;
function showToast(msg) {
  const el = document.getElementById("toast");
  el.textContent = msg;
  el.classList.remove("hidden");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => el.classList.add("hidden"), 3600);
}

async function refreshAll() {
  try {
    state.connectionMode = await api.getConnectionMode();
    const ws = await api.getWorkspace(state.currentEmployeeId);
    state.workspace = ws;

    // Fetch pending decision counts for all colleagues so switcher shows live Needs You badges!
    const counts = {};
    await Promise.all(
      ws.colleagues.map(async (col) => {
        if (col.id === ws.current_employee.id) {
          counts[col.id] = ws.pending_decisions.length;
        } else {
          try {
            const other = await api.getWorkspace(col.id);
            counts[col.id] = other.pending_decisions.length;
          } catch (_) {
            counts[col.id] = 0;
          }
        }
      })
    );
    state.colleaguePendingCounts = counts;
    render();
  } catch (err) {
    showToast(`加载工作区失败：${err.message || err}`);
  }
}

function render() {
  const ws = state.workspace;
  if (!ws) return;

  // Header & runtime status
  document.getElementById("org-name").textContent = ws.organization.name;
  document.getElementById("actor-avatar").textContent = ws.current_employee.avatar_initials;
  document.getElementById("actor-name").textContent = ws.current_employee.name;
  document.getElementById("actor-role").textContent = `${ws.current_employee.department_name} · ${ws.current_employee.role}`;
  document.getElementById("actor-agent").textContent =
    `个人代理：${ws.current_employee.agent_name} · 常规协作静默完成，敏感与冲突事项自动汇总至决策收件箱`;

  const modeEl = document.getElementById("runtime-mode-pill");
  if (state.connectionMode.mode === "remote_server") {
    modeEl.textContent = "远程 Server";
  } else if (state.connectionMode.mode === "http_server") {
    modeEl.textContent = "Web Server";
  } else {
    modeEl.textContent = "本地 Rust 内核";
  }
  document.getElementById("model-provider-label").textContent = ws.model_provider;

  // Employee switcher (desktop sidebar + mobile dropdown)
  const switcher = document.getElementById("employee-switcher");
  const mobileSel = document.getElementById("mobile-employee-select");
  switcher.innerHTML = ws.colleagues
    .map((col) => {
      const pending = state.colleaguePendingCounts[col.id] || 0;
      const active = col.id === ws.current_employee.id ? "active" : "";
      const badge = pending > 0
        ? `<span class="pill pill-accent" title="待处理决策">${pending}</span>`
        : `<span class="pill pill-zero">0</span>`;
      return `
        <button class="emp-item ${active}" data-emp-id="${escapeHtml(col.id)}">
          <div class="emp-main">
            <div class="emp-avatar">${escapeHtml(col.avatar_initials)}</div>
            <div>
              <div class="emp-name">${escapeHtml(col.name)}</div>
              <div class="emp-dept">${escapeHtml(col.department_name)} · ${escapeHtml(col.role)}</div>
            </div>
          </div>
          ${badge}
        </button>`;
    })
    .join("");

  mobileSel.innerHTML = ws.colleagues
    .map((col) => {
      const pending = state.colleaguePendingCounts[col.id] || 0;
      const sel = col.id === ws.current_employee.id ? "selected" : "";
      return `<option value="${escapeHtml(col.id)}" ${sel}>${escapeHtml(col.name)} (${col.department_name})${pending > 0 ? ` [${pending}待决]` : ""}</option>`;
    })
    .join("");

  switcher.querySelectorAll(".emp-item").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.currentEmployeeId = btn.dataset.empId;
      refreshAll();
    });
  });

  // Nav badges
  const inboxBadge = document.getElementById("nav-badge-inbox");
  inboxBadge.textContent = ws.pending_decisions.length;
  inboxBadge.className = ws.pending_decisions.length > 0 ? "pill pill-accent" : "pill pill-zero";
  document.getElementById("nav-badge-matters").textContent = ws.matters.length;
  document.getElementById("nav-badge-calendar").textContent = ws.calendar_events.length;
  document.getElementById("nav-badge-kb").textContent = ws.knowledge_docs.length;
  document.getElementById("nav-badge-audit").textContent = ws.audit_events.length;

  // Structured attendee/target pickers
  const others = ws.colleagues.filter((c) => c.id !== ws.current_employee.id);
  const renderPicker = (containerId, name) => {
    const el = document.getElementById(containerId);
    el.innerHTML = others
      .map(
        (c, idx) => `
      <label class="picker-pill">
        <input type="checkbox" name="${name}" value="${escapeHtml(c.id)}" ${idx === 0 ? "checked" : ""} />
        <span>${escapeHtml(c.name)}（${escapeHtml(c.department_name)}）</span>
      </label>`
      )
      .join("");
  };
  renderPicker("mtg-attendees", "mtg-att");
  renderPicker("inq-targets", "inq-tgt");

  renderInbox(ws);
  renderMatters(ws);
  renderCalendar(ws);
  renderKnowledgeAndPolicy(ws);
  renderAudit(ws);
  syncTabVisibility();
}

function renderInbox(ws) {
  const pendingEl = document.getElementById("pending-decisions-list");
  if (ws.pending_decisions.length === 0) {
    pendingEl.innerHTML = `
      <div class="empty-state">
        ✨ 当前视角（<strong>${escapeHtml(ws.current_employee.name)}</strong>）暂无需要人工介入的决策卡片。<br/>
        试试点击上方「一键演示场景」触发跨部门会议或敏感查数，再切换到目标同事视角审批。
      </div>`;
  } else {
    pendingEl.innerHTML = ws.pending_decisions
      .map(
        (card) => `
      <article class="card" data-card-id="${escapeHtml(card.id)}">
        <div class="card-top">
          <div>
            <h3 class="card-title">${escapeHtml(card.title)}</h3>
            <div class="card-meta">发起人：${escapeHtml(card.requester_name)} · ${formatCnDateTime(card.created_at)}</div>
          </div>
          <div class="badge-row">
            ${levelBadge(card.permission_level)}
            <span class="badge badge-amber">Needs You</span>
          </div>
        </div>
        <p style="margin:6px 0;font-size:14px;">${escapeHtml(card.summary)}</p>
        <div class="callout callout-warn">升级原因：${escapeHtml(card.reason_for_escalation)}</div>
        ${
          card.proposed_slot
            ? `<div class="callout callout-jade">建议公共空闲时段：${escapeHtml(formatSlotCn(card.proposed_slot))}</div>`
            : ""
        }
        ${
          card.proposed_response
            ? `<div class="callout"><strong>仅您可见的知识库草稿 / 建议答复：</strong>\n${escapeHtml(card.proposed_response)}</div>`
            : ""
        }
        <textarea class="decision-reply-input" rows="2" placeholder="可选：输入脱敏后的回复、补充说明或拒绝理由…">${escapeHtml(card.proposed_response || "")}</textarea>
        <div class="decision-actions">
          <button class="btn btn-primary btn-sm" data-dec-action="approve">直接批准</button>
          <button class="btn btn-secondary btn-sm" data-dec-action="approve_with_reply">按编辑内容脱敏/补充后批准</button>
          <button class="btn btn-danger btn-sm" data-dec-action="reject">拒绝</button>
        </div>
      </article>`
      )
      .join("");

    pendingEl.querySelectorAll("[data-dec-action]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const cardEl = btn.closest("[data-card-id]");
        const cardId = cardEl.dataset.cardId;
        const action = btn.dataset.decAction;
        const reply = cardEl.querySelector(".decision-reply-input").value.trim();
        try {
          await api.resolveDecision({
            actor_employee_id: state.currentEmployeeId,
            decision_card_id: cardId,
            action,
            reply: reply || null,
          });
          showToast("决策已提交，A2A 协作事项状态已自动同步！");
          await refreshAll();
        } catch (err) {
          showToast(`提交失败：${err.message || err}`);
        }
      });
    });
  }

  const resolvedSec = document.getElementById("resolved-decisions-section");
  const resolvedEl = document.getElementById("resolved-decisions-list");
  if (ws.resolved_decisions.length === 0) {
    resolvedSec.classList.add("hidden");
  } else {
    resolvedSec.classList.remove("hidden");
    resolvedEl.innerHTML = ws.resolved_decisions
      .map(
        (card) => `
      <article class="card">
        <div class="card-top">
          <div>
            <h3 class="card-title">${escapeHtml(card.title)}</h3>
            <div class="card-meta">发起人：${escapeHtml(card.requester_name)} · 处理时间：${formatCnDateTime(card.resolved_at)}</div>
          </div>
          <span class="badge ${card.status === "rejected" ? "badge-red" : "badge-jade"}">${escapeHtml(card.status)}</span>
        </div>
        <div class="card-meta">审批答复：${escapeHtml(card.human_reply || "已批准")}</div>
      </article>`
      )
      .join("");
  }
}

function renderMatters(ws) {
  const el = document.getElementById("matters-list");
  if (ws.matters.length === 0) {
    el.innerHTML = `
      <div class="empty-state">
        暂无协作事项。在上方「个人 Agent 指令框」输入目标或点击一键演示场景即可发起 A2A 协商。
      </div>`;
    return;
  }

  const empMap = Object.fromEntries(ws.colleagues.map((c) => [c.id, c]));

  el.innerHTML = ws.matters
    .map((m) => {
      const envelopesHtml = m.envelopes
        .map((env) => {
          const from = empMap[env.from_employee_id];
          const to = empMap[env.to_employee_id];
          const fromLabel = from ? `${from.agent_name} (${from.name})` : env.from_agent_id;
          const toLabel = to ? `${to.agent_name} (${to.name})` : env.to_agent_id;
          return `
          <div class="envelope-row">
            <div class="envelope-head">
              <strong>${escapeHtml(fromLabel)} → ${escapeHtml(toLabel)}</strong>
              <div class="badge-row">
                ${levelBadge(env.permission_level)}
                ${envelopeStatusBadge(env.status)}
              </div>
            </div>
            <div class="card-meta">目标：${escapeHtml(env.goal)}</div>
            ${env.response_summary ? `<div style="margin-top:4px;">${escapeHtml(env.response_summary)}</div>` : ""}
          </div>`;
        })
        .join("");

      const actionsHtml = m.action_items.length
        ? `<div class="action-items-box">
            <div class="section-eyebrow">跟进行动项（Follow-ups）</div>
            ${m.action_items
              .map(
                (a) => `
              <label class="action-item ${a.done ? "done" : ""}">
                <input type="checkbox" data-toggle-action="${escapeHtml(a.id)}" data-matter-id="${escapeHtml(m.id)}" ${a.done ? "checked" : ""} />
                <span><strong>${escapeHtml(a.owner_name)}：</strong>${escapeHtml(a.description)}</span>
              </label>`
              )
              .join("")}
          </div>`
        : "";

      const notesHtml = `
        <div class="notes-box">
          <div class="section-eyebrow">人类行内补充（Inline Notes）</div>
          ${m.notes
            .map(
              (n) => `
            <div class="note-item">
              <div class="note-meta">${escapeHtml(n.author_name)} · ${formatCnDateTime(n.created_at)}</div>
              <div>${escapeHtml(n.content)}</div>
            </div>`
            )
            .join("")}
          <form class="note-form" data-note-matter="${escapeHtml(m.id)}">
            <input type="text" placeholder="在当前事项内留下一句简短说明…" required />
            <button type="submit" class="btn btn-ghost btn-sm">补充说明</button>
          </form>
        </div>`;

      return `
      <article class="card">
        <div class="card-top">
          <div>
            <h3 class="card-title">${escapeHtml(m.title)}</h3>
            <div class="card-meta">
              意图：${m.intent === "meeting_coordination" ? "会议与日程协调" : "跨部门查数与进度同步"} · 更新于 ${formatCnDateTime(m.updated_at)}
            </div>
          </div>
          <div class="badge-row">
            ${matterStatusBadge(m.status)}
            ${m.booked_slot ? `<span class="badge badge-blue">📅 ${escapeHtml(formatSlotCn(m.booked_slot))}</span>` : ""}
          </div>
        </div>
        <div class="callout">${escapeHtml(m.summary || m.goal)}</div>
        <div class="envelope-list">${envelopesHtml}</div>
        ${actionsHtml}
        ${notesHtml}
      </article>`;
    })
    .join("");

  el.querySelectorAll("[data-toggle-action]").forEach((cb) => {
    cb.addEventListener("change", async () => {
      try {
        await api.toggleActionItem(state.currentEmployeeId, cb.dataset.matterId, cb.dataset.toggleAction);
        await refreshAll();
      } catch (err) {
        showToast(`更新行动项失败：${err.message || err}`);
      }
    });
  });

  el.querySelectorAll("[data-note-matter]").forEach((form) => {
    form.addEventListener("submit", async (e) => {
      e.preventDefault();
      const input = form.querySelector("input");
      const content = input.value.trim();
      if (!content) return;
      try {
        await api.addInlineNote(state.currentEmployeeId, form.dataset.noteMatter, content);
        input.value = "";
        showToast("已添加行内补充说明并写入审计日志");
        await refreshAll();
      } catch (err) {
        showToast(`添加备注失败：${err.message || err}`);
      }
    });
  });
}

function renderCalendar(ws) {
  const listEl = document.getElementById("calendar-list");
  // Default tomorrow date in calendar add form
  const dateInput = document.getElementById("cal-date");
  if (!dateInput.value) {
    const tomorrow = new Date(Date.now() + 24 * 3600 * 1000 + 8 * 3600 * 1000);
    dateInput.value = tomorrow.toISOString().slice(0, 10);
  }

  if (ws.calendar_events.length === 0) {
    listEl.innerHTML = `<div class="empty-state">当前暂无日程安排。</div>`;
    return;
  }

  listEl.innerHTML = ws.calendar_events
    .map(
      (ev) => `
    <article class="card">
      <div class="card-top">
        <div>
          <h3 class="card-title">${escapeHtml(ev.title)}</h3>
          <div class="card-meta">🕒 ${escapeHtml(formatSlotCn(ev.slot))}</div>
        </div>
        <div class="badge-row">
          ${ev.matter_id ? `<span class="badge badge-jade">A2A 自动预订</span>` : `<span class="badge badge-slate">已有日程</span>`}
          ${levelBadge(ev.visibility)}
        </div>
      </div>
      ${ev.notes ? `<div class="card-meta">${escapeHtml(ev.notes)}</div>` : ""}
    </article>`
    )
    .join("");
}

function renderKnowledgeAndPolicy(ws) {
  const kbEl = document.getElementById("kb-list");
  kbEl.innerHTML = ws.knowledge_docs
    .map(
      (doc) => `
    <article class="card">
      <div class="card-top">
        <div>
          <h3 class="card-title">${escapeHtml(doc.title)}</h3>
          <div class="card-meta">标签：${escapeHtml(doc.tags.join(" · ") || "无")}</div>
        </div>
        ${levelBadge(doc.permission_level)}
      </div>
      <p style="margin:6px 0 0;font-size:13px;color:#334155;">${escapeHtml(doc.content)}</p>
    </article>`
    )
    .join("");

  const pol = ws.policy;
  document.getElementById("pol-same-dept").checked = pol.auto_accept_same_dept_meetings;
  document.getElementById("pol-cross-dept").checked = pol.auto_accept_cross_dept_meetings;
  document.getElementById("pol-cross-kb").checked = pol.allow_cross_dept_department_kb;
  document.getElementById("pol-max-min").value = pol.max_auto_meeting_minutes;
  document.getElementById("pol-kb-max").value = pol.kb_auto_reply_max_level;
  document.getElementById("pol-keywords").value = (pol.require_confirmation_keywords || []).join(", ");
}

function renderAudit(ws) {
  const el = document.getElementById("audit-list");
  if (ws.audit_events.length === 0) {
    el.innerHTML = `<div class="empty-state" style="border:none;">尚无审计记录，发起一次 A2A 协作后将在此实时沉淀。</div>`;
    return;
  }

  const rows = ws.audit_events
    .map(
      (ev) => `
    <tr>
      <td style="white-space:nowrap;">${formatCnDateTime(ev.timestamp)}</td>
      <td><span class="badge ${ev.kind === "permission_denied" ? "badge-red" : "badge-blue"}">${escapeHtml(auditKindLabel(ev.kind))}</span></td>
      <td>${levelBadge(ev.permission_level)}</td>
      <td>${escapeHtml(ev.summary)}</td>
    </tr>`
    )
    .join("");

  el.innerHTML = `
    <table class="audit-table">
      <thead>
        <tr>
          <th>时间 (UTC+8)</th>
          <th>事件类型</th>
          <th>权限级别</th>
          <th>审计摘要</th>
        </tr>
      </thead>
      <tbody>${rows}</tbody>
    </table>`;
}

function syncTabVisibility() {
  document.querySelectorAll(".nav-btn").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.tab === state.activeTab);
  });
  document.querySelectorAll(".tab-panel").forEach((panel) => {
    panel.classList.toggle("hidden", panel.id !== `tab-${state.activeTab}`);
  });
}

function bindEvents() {
  // Navigation tabs
  document.querySelectorAll(".nav-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.activeTab = btn.dataset.tab;
      syncTabVisibility();
    });
  });

  // Mobile switcher
  document.getElementById("mobile-employee-select").addEventListener("change", (e) => {
    state.currentEmployeeId = e.target.value;
    refreshAll();
  });

  // Command mode tabs
  document.querySelectorAll("[data-cmd-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const mode = btn.dataset.cmdMode;
      document.querySelectorAll("[data-cmd-mode]").forEach((b) => b.classList.toggle("active", b === btn));
      ["natural", "meeting", "inquiry"].forEach((m) => {
        document.getElementById(`cmd-panel-${m}`).classList.toggle("hidden", m !== mode);
      });
    });
  });

  // Natural language presets
  document.querySelectorAll("[data-preset]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const text = btn.dataset.preset;
      document.getElementById("natural-command-input").value = text;
      await submitNaturalCommand(text);
    });
  });

  // Natural language form
  document.getElementById("natural-command-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const input = document.getElementById("natural-command-input");
    const text = input.value.trim();
    if (!text) return;
    await submitNaturalCommand(text);
    input.value = "";
  });

  // Structured meeting form
  document.getElementById("cmd-panel-meeting").addEventListener("submit", async (e) => {
    e.preventDefault();
    const attendees = [...document.querySelectorAll('input[name="mtg-att"]:checked')].map((i) => i.value);
    try {
      const matter = await api.coordinateMeeting({
        initiator_employee_id: state.currentEmployeeId,
        attendee_employee_ids: attendees,
        title: document.getElementById("mtg-title").value.trim(),
        agenda: document.getElementById("mtg-agenda").value.trim(),
        duration_minutes: Number(document.getElementById("mtg-duration").value),
        window_start: null,
        window_end: null,
      });
      state.activeTab = "matters";
      showToast(`会议协商已发起（状态：${matter.status}）`);
      e.target.reset();
      await refreshAll();
    } catch (err) {
      showToast(`发起失败：${err.message || err}`);
    }
  });

  // Structured inquiry form
  document.getElementById("cmd-panel-inquiry").addEventListener("submit", async (e) => {
    e.preventDefault();
    const targets = [...document.querySelectorAll('input[name="inq-tgt"]:checked')].map((i) => i.value);
    try {
      const matter = await api.inquireCrossDept({
        initiator_employee_id: state.currentEmployeeId,
        target_employee_ids: targets,
        topic: document.getElementById("inq-topic").value.trim(),
        question: document.getElementById("inq-question").value.trim(),
        requested_level: document.getElementById("inq-level").value,
      });
      state.activeTab = "matters";
      showToast(`跨部门问询已派发（状态：${matter.status}）`);
      e.target.reset();
      await refreshAll();
    } catch (err) {
      showToast(`发起失败：${err.message || err}`);
    }
  });

  // Calendar add
  document.getElementById("calendar-add-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const date = document.getElementById("cal-date").value;
    const st = document.getElementById("cal-start-time").value;
    const en = document.getElementById("cal-end-time").value;
    try {
      await api.addCalendarEvent({
        owner_employee_id: state.currentEmployeeId,
        title: document.getElementById("cal-title").value.trim(),
        start: new Date(`${date}T${st}:00+08:00`).toISOString(),
        end: new Date(`${date}T${en}:00+08:00`).toISOString(),
        visibility: "department",
        notes: "手动添加的内置日程",
      });
      document.getElementById("cal-title").value = "";
      showToast("已添加到个人内置日程");
      await refreshAll();
    } catch (err) {
      showToast(`添加日程失败：${err.message || err}`);
    }
  });

  // KB add
  document.getElementById("kb-add-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const tags = document
      .getElementById("kb-tags")
      .value.split(/[,，]/)
      .map((s) => s.trim())
      .filter(Boolean);
    try {
      await api.addKnowledgeDoc({
        owner_employee_id: state.currentEmployeeId,
        title: document.getElementById("kb-title").value.trim(),
        tags,
        content: document.getElementById("kb-content").value.trim(),
        permission_level: document.getElementById("kb-level").value,
      });
      e.target.reset();
      showToast("已写入受权知识库");
      await refreshAll();
    } catch (err) {
      showToast(`保存失败：${err.message || err}`);
    }
  });

  // Policy update
  document.getElementById("policy-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const keywords = document
      .getElementById("pol-keywords")
      .value.split(/[,，]/)
      .map((s) => s.trim())
      .filter(Boolean);
    try {
      await api.updatePolicy({
        employee_id: state.currentEmployeeId,
        auto_accept_same_dept_meetings: document.getElementById("pol-same-dept").checked,
        auto_accept_cross_dept_meetings: document.getElementById("pol-cross-dept").checked,
        max_auto_meeting_minutes: Number(document.getElementById("pol-max-min").value) || 60,
        kb_auto_reply_max_level: document.getElementById("pol-kb-max").value,
        allow_cross_dept_department_kb: document.getElementById("pol-cross-kb").checked,
        cross_org_allowed: false,
        require_confirmation_keywords: keywords,
      });
      showToast("个人 Agent 授权策略已更新并写入审计日志");
      await refreshAll();
    } catch (err) {
      showToast(`更新策略失败：${err.message || err}`);
    }
  });

  // Reset demo
  document.getElementById("btn-reset-demo").addEventListener("click", async () => {
    try {
      await api.resetDemo();
      showToast("已重置模拟企业数据（星云智造科技）");
      await refreshAll();
    } catch (err) {
      showToast(`重置失败：${err.message || err}`);
    }
  });

  // Server modal
  const modal = document.getElementById("server-modal");
  document.getElementById("btn-server-modal").addEventListener("click", () => {
    document.getElementById("server-url-input").value = state.connectionMode.server_url || "";
    modal.classList.remove("hidden");
  });
  document.getElementById("btn-close-modal").addEventListener("click", () => modal.classList.add("hidden"));
  document.getElementById("btn-save-server").addEventListener("click", async () => {
    const url = document.getElementById("server-url-input").value.trim();
    try {
      await api.setServerUrl(url || null);
      modal.classList.add("hidden");
      showToast(url ? `已切换至远程服务端：${url}` : "已切换回本地嵌入式 Rust 内核");
      await refreshAll();
    } catch (err) {
      showToast(`切换失败：${err.message || err}`);
    }
  });
}

async function submitNaturalCommand(text) {
  try {
    const res = await api.executeCommand(state.currentEmployeeId, text);
    state.activeTab = "matters";
    const statusText =
      res.matter.status === "waiting_human_decision"
        ? "已派发并有事项升级至目标同事的决策收件箱（可切换左侧员工视角审批）"
        : "已由个人 Agent 静默自动完成！";
    showToast(`「${res.matter.title}」${statusText}`);
    await refreshAll();
  } catch (err) {
    showToast(`执行失败：${err.message || err}`);
  }
}

window.addEventListener("DOMContentLoaded", () => {
  bindEvents();
  refreshAll();
});
