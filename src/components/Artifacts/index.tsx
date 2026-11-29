import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  artifactsApi,
  boardApi,
  openPath,
  type KoiTodo,
  type SessionArtifact,
} from "../../services/tauri";
import "./Artifacts.css";

const FILTERABLE_TYPES = ["file", "image", "report", "link", "document"] as const;

function artifactIcon(type: string): string {
  switch (type.toLowerCase()) {
    case "image":
      return "IMG";
    case "link":
    case "url":
      return "URL";
    case "report":
      return "RPT";
    case "document":
      return "DOC";
    default:
      return "FILE";
  }
}

function formatTime(value: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
}

function isWebUri(value: string): boolean {
  return /^https?:\/\//i.test(value);
}

/** Artifacts carry an optional `{"todo_id": ...}` in metadata_json (Step10). */
function parseTodoId(artifact: SessionArtifact): string | null {
  if (!artifact.metadata_json) return null;
  try {
    const meta = JSON.parse(artifact.metadata_json) as { todo_id?: unknown };
    return typeof meta?.todo_id === "string" && meta.todo_id ? meta.todo_id : null;
  } catch {
    return null;
  }
}

export default function Artifacts() {
  const { t } = useTranslation();
  const [items, setItems] = useState<SessionArtifact[]>([]);
  const [todoTitles, setTodoTitles] = useState<Map<string, string>>(new Map());
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [typeFilter, setTypeFilter] = useState<string>("all");
  const [query, setQuery] = useState("");

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const [arts, todos] = await Promise.all([
        artifactsApi.listGlobal(500),
        boardApi.listTodos().catch(() => [] as KoiTodo[]),
      ]);
      setItems(arts);
      setTodoTitles(new Map(todos.map((td) => [td.id, td.title])));
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  const availableTypes = useMemo(() => {
    const present = new Set(items.map((a) => a.artifact_type.toLowerCase()));
    return FILTERABLE_TYPES.filter((ty) => present.has(ty));
  }, [items]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return items.filter((a) => {
      if (typeFilter !== "all" && a.artifact_type.toLowerCase() !== typeFilter) return false;
      if (!q) return true;
      return (
        a.name.toLowerCase().includes(q) ||
        (a.content_summary ?? "").toLowerCase().includes(q)
      );
    });
  }, [items, typeFilter, query]);

  const copyText = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      /* clipboard unavailable (non-secure context) — silently ignore */
    }
  };

  /** Download the summary/uri as a small markdown file (report-style export). */
  const exportArtifact = (artifact: SessionArtifact) => {
    const body = [artifact.content_summary, artifact.uri].filter(Boolean).join("\n\n");
    const blob = new Blob([`# ${artifact.name}\n\n${body}\n`], { type: "text/markdown" });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = `${artifact.name.replace(/[\\/:*?"<>|]/g, "_")}.md`;
    anchor.click();
    URL.revokeObjectURL(url);
  };

  return (
    <div className="artifacts-page">
      <div className="artifacts-toolbar">
        <h2>{t("artifacts.title")}</h2>
        <input
          className="artifacts-search"
          type="search"
          placeholder={t("artifacts.searchPlaceholder")}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          aria-label={t("artifacts.searchPlaceholder")}
        />
        <button type="button" className="artifacts-refresh" onClick={() => load()}>
          {t("artifacts.refresh")}
        </button>
      </div>

      <div className="artifacts-filters" role="tablist" aria-label={t("artifacts.title")}>
        <button
          type="button"
          role="tab"
          aria-selected={typeFilter === "all"}
          className={`artifacts-chip ${typeFilter === "all" ? "active" : ""}`}
          onClick={() => setTypeFilter("all")}
        >
          {t("artifacts.filterAll")}
        </button>
        {availableTypes.map((ty) => (
          <button
            key={ty}
            type="button"
            role="tab"
            aria-selected={typeFilter === ty}
            className={`artifacts-chip ${typeFilter === ty ? "active" : ""}`}
            onClick={() => setTypeFilter(ty)}
          >
            {t(`artifacts.type.${ty}`)}
          </button>
        ))}
      </div>

      {loading && <div className="artifacts-empty">{t("artifacts.loading")}</div>}
      {error && <div className="artifacts-error">{error}</div>}
      {!loading && !error && filtered.length === 0 && (
        <div className="artifacts-empty">
          {items.length === 0 ? t("artifacts.empty") : t("artifacts.noResults")}
        </div>
      )}

      <div className="artifacts-grid">
        {filtered.map((artifact) => {
          const todoId = parseTodoId(artifact);
          const todoTitle = todoId ? (todoTitles.get(todoId) ?? todoId.slice(0, 8)) : null;
          return (
            <div key={artifact.id} className="artifact-card">
              <div className="artifact-icon" aria-hidden="true">
                {artifactIcon(artifact.artifact_type)}
              </div>
              <div className="artifact-main">
                <div className="artifact-title-row">
                  <span className="artifact-title">{artifact.name}</span>
                  <span className="artifact-type">
                    {t(`artifacts.type.${artifact.artifact_type.toLowerCase()}`)}
                  </span>
                </div>
                {artifact.content_summary && (
                  <div className="artifact-summary">{artifact.content_summary}</div>
                )}
                {artifact.uri &&
                  (isWebUri(artifact.uri) ? (
                    <a className="artifact-uri" href={artifact.uri} target="_blank" rel="noreferrer">
                      {artifact.uri}
                    </a>
                  ) : (
                    <button
                      type="button"
                      className="artifact-uri artifact-uri-button"
                      onClick={() => openPath(artifact.uri!)}
                    >
                      {artifact.uri}
                    </button>
                  ))}
                <div className="artifact-meta">
                  {artifact.source_tool && <span>{artifact.source_tool}</span>}
                  {todoId && (
                    <span className="artifact-todo-badge" title={todoId}>
                      📋 {todoTitle}
                    </span>
                  )}
                  <span>{formatTime(artifact.created_at)}</span>
                </div>
                <div className="artifact-actions">
                  {artifact.uri && !isWebUri(artifact.uri) && (
                    <button type="button" onClick={() => openPath(artifact.uri!)}>
                      {t("artifacts.open")}
                    </button>
                  )}
                  {artifact.uri && (
                    <button type="button" onClick={() => copyText(artifact.uri!)}>
                      {t("artifacts.copyPath")}
                    </button>
                  )}
                  <button type="button" onClick={() => exportArtifact(artifact)}>
                    {t("artifacts.export")}
                  </button>
                </div>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
