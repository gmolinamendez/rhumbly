(() => {
  "use strict";

  let sessionToken = "";

  const authForm = document.getElementById("auth-form");
  const tokenInput = document.getElementById("token-input");
  const healthBadge = document.getElementById("health-badge");
  const healthSummary = document.getElementById("health-summary");
  const refreshBtn = document.getElementById("refresh-btn");
  const graphMeta = document.getElementById("graph-meta");
  const graphSvg = document.getElementById("graph-svg");
  const selectionMeta = document.getElementById("selection-meta");
  const evidenceSnippet = document.getElementById("evidence-snippet");

  async function apiGet(path) {
    if (!sessionToken) {
      throw new Error("Enter a session token first.");
    }
    const response = await fetch(path, {
      method: "GET",
      headers: {
        Authorization: "Bearer " + sessionToken
      }
    });
    const data = await response.json();
    if (!response.ok) {
      throw new Error(data.error || ("HTTP " + response.status));
    }
    return data;
  }

  async function loadHealth() {
    const health = await apiGet("/api/health");
    healthBadge.textContent = health.freshness;
    healthBadge.className = "badge " + (health.freshness === "fresh" ? "badge-fresh" : "badge-stale");
    healthSummary.textContent =
      "generation=" + (health.generation ?? "none") +
      " | revision=" + (health.revision ?? "none") +
      " | files=" + health.counts.files +
      " | symbols=" + health.counts.symbols +
      " | references=" + health.counts.references;
  }

  function buildGraphUrl() {
    const params = new URLSearchParams();
    params.set("mode", document.getElementById("mode-select").value);
    const prefix = document.getElementById("prefix-input").value.trim();
    if (prefix) params.set("prefix", prefix);
    const kind = document.getElementById("kind-select").value;
    if (kind) params.set("kind", kind);
    params.set("min_certainty", document.getElementById("certainty-select").value);
    params.set("max_nodes", document.getElementById("max-nodes-input").value || "200");
    params.set("max_edges", document.getElementById("max-edges-input").value || "500");
    return "/api/graph?" + params.toString();
  }

  async function loadGraph() {
    try {
      await loadHealth();
      const graph = await apiGet(buildGraphUrl());
      const trunc = graph.truncated ? (" | truncated: " + graph.truncation_reasons.join(", ")) : "";
      graphMeta.textContent =
        "mode=" + graph.mode +
        " | nodes=" + graph.totals.returned_nodes + "/" + graph.totals.total_nodes +
        " | edges=" + graph.totals.returned_edges + "/" + graph.totals.total_edges +
        trunc;
      renderGraph(graph);
    } catch (err) {
      graphMeta.textContent = "Error: " + err.message;
    }
  }

  function clearSvg() {
    while (graphSvg.firstChild) {
      graphSvg.removeChild(graphSvg.firstChild);
    }
  }

  function svgEl(tag, attrs) {
    const el = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [k, v] of Object.entries(attrs)) {
      el.setAttribute(k, String(v));
    }
    return el;
  }

  function renderGraph(graph) {
    clearSvg();
    const nodes = graph.nodes || [];
    const edges = graph.edges || [];
    const cols = Math.max(1, Math.ceil(Math.sqrt(nodes.length || 1)));
    const cellW = 220;
    const cellH = 95;
    const padX = 120;
    const padY = 65;
    const width = Math.max(1200, cols * cellW + padX);
    const rows = Math.max(1, Math.ceil(nodes.length / cols));
    const height = Math.max(760, rows * cellH + padY);
    graphSvg.setAttribute("viewBox", "0 0 " + width + " " + height);

    const pos = new Map();
    nodes.forEach((node, idx) => {
      const col = idx % cols;
      const row = Math.floor(idx / cols);
      pos.set(node.id, { x: padX + col * cellW, y: padY + row * cellH });
    });

    edges.forEach((edge) => {
      const src = pos.get(edge.source);
      const dst = pos.get(edge.target);
      if (!src || !dst) return;
      const stroke = edge.certainty === "explicit" ? "#2ea043" : "#d29922";
      const line = svgEl("line", {
        x1: src.x,
        y1: src.y,
        x2: dst.x,
        y2: dst.y,
        stroke,
        "stroke-width": Math.min(4, 1 + Math.log2(edge.weight || 1)),
        "stroke-opacity": "0.65",
        class: "graph-edge"
      });
      line.addEventListener("click", () => inspectItem("Edge", edge));
      graphSvg.appendChild(line);
    });

    nodes.forEach((node) => {
      const p = pos.get(node.id);
      if (!p) return;
      const group = svgEl("g", { class: "graph-node" });
      const rect = svgEl("rect", {
        x: p.x - 90,
        y: p.y - 22,
        width: 180,
        height: 44,
        rx: 6,
        fill: "#171e26",
        stroke: node.node_type === "group" ? "#3b82f6" : "#8b949e",
        "stroke-width": "1.5"
      });
      const label = svgEl("text", {
        x: p.x,
        y: p.y - 2,
        "text-anchor": "middle",
        fill: "#e6edf3",
        "font-size": "12"
      });
      label.textContent = truncateText(node.label, 24);
      const sub = svgEl("text", {
        x: p.x,
        y: p.y + 14,
        "text-anchor": "middle",
        fill: "#8b949e",
        "font-size": "10"
      });
      sub.textContent = node.node_type === "group"
        ? (node.file_count + " files / " + node.symbol_count + " syms")
        : node.kind;
      group.appendChild(rect);
      group.appendChild(label);
      group.appendChild(sub);
      group.addEventListener("click", () => inspectItem("Node", node));
      graphSvg.appendChild(group);
    });
  }

  function truncateText(value, maxLen) {
    return value.length > maxLen ? value.slice(0, maxLen - 3) + "..." : value;
  }

  async function inspectItem(role, item) {
    const prov = item.provenance || {};
    const lines = [
      role + ": " + (item.label || item.kind),
      "kind: " + item.kind,
      "certainty: " + (prov.certainty || item.certainty || "unknown"),
      "extractor: " + (prov.extractor || "unknown"),
      "file_hash: " + (prov.file_hash || "none")
    ];
    if (item.certainty_counts) {
      lines.push("certainty_counts: " + JSON.stringify(item.certainty_counts));
    }
    if (item.edge_kind_counts) {
      lines.push("edge_kind_counts: " + JSON.stringify(item.edge_kind_counts));
    }
    selectionMeta.textContent = lines.join("\n");
    evidenceSnippet.textContent = "";

    const path = item.path || (item.source && item.source.startsWith("file:") ? item.source.slice(5) : null);
    if (!path && !prov.range) {
      return;
    }
    const targetPath = path || await resolvePathFromSelection(item);
    if (!targetPath) return;

    const start = prov.range ? prov.range.start : 0;
    const end = prov.range ? prov.range.end : 4096;
    try {
      const url = "/api/evidence?path=" + encodeURIComponent(targetPath) + "&start=" + start + "&end=" + end;
      const ev = await apiGet(url);
      selectionMeta.textContent += "\nverified: " + ev.path + " [" + ev.start + ".." + ev.end + "] (" + ev.freshness + ")";
      evidenceSnippet.textContent = ev.snippet;
    } catch (err) {
      evidenceSnippet.textContent = "Evidence error: " + err.message;
    }
  }

  async function resolvePathFromSelection(item) {
    if (typeof item.source === "string" && item.source.startsWith("sym:")) {
      const rest = item.source.slice(4);
      const idx = rest.indexOf(":");
      return idx > 0 ? rest.slice(0, idx) : null;
    }
    return null;
  }

  authForm.addEventListener("submit", (event) => {
    event.preventDefault();
    sessionToken = tokenInput.value.trim();
    tokenInput.value = "";
    loadGraph();
  });

  refreshBtn.addEventListener("click", () => {
    loadGraph();
  });
})();
