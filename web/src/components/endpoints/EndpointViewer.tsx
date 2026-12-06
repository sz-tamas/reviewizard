import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { api } from "../../api/api";
import type { Endpoint } from "../../api/endpointTypes";
import { usePanelResize } from "../../hooks/usePanelResize";
import { PaneRail } from "../PaneRail";
import { IconChevronLeft, IconChevronRight } from "../icons";
import { ProjectIdentity } from "../ProjectIdentity";
import { ProjectsBackLink } from "../ProjectsBackLink";
import { SearchInput } from "../SearchInput";
import { EndpointDetails, EndpointFacts } from "./EndpointDetails";
import { buildTree, endpointId, EndpointTree, Method } from "./EndpointTree";

const methods = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
const protections = ["public", "authenticated", "restricted", "conditional", "unknown"];

function emptyInventory(data: Awaited<ReturnType<typeof api.projectEndpoints>>) {
  switch (data.status) {
    case "unsupported_language":
      return `Unsupported language: ${data.unsupported_languages.join(", ")}. The index supports Rust, TypeScript, and Python.`;
    case "no_source_files":
      return "No recognized source files found in the working tree.";
    case "no_endpoints":
      return data.unregistered.length
        ? "No registered endpoints found. Switch to Unregistered to inspect detached routes."
        : `No endpoints found in ${data.languages.join(", ")} source. The index supports Axum, Express, Fastify, FastAPI, Flask, and Next.js App Router.`;
    case "ready":
      return "No matching endpoints.";
  }
}

export function EndpointViewer({ project }: { project: number }) {
  const query = useQuery({
    queryKey: ["project", project, "endpoints"],
    queryFn: ({ signal }) => api.projectEndpoints(project, signal),
    refetchOnMount: "always",
    refetchOnWindowFocus: false,
    retry: false,
  });
  const { data: identity } = useQuery({
    queryKey: ["projects"],
    queryFn: ({ signal }) => api.projects(signal),
    select: (projects) => projects.find(({ id }) => id === project),
  });
  const panes = usePanelResize("endpoints");
  const [scope, setScope] = useState<"registered" | "unregistered">("registered");
  const [selection, select] = useState<string>("/");
  const [path, setPath] = useState("");
  const [method, setMethod] = useState("");
  const [protection, setProtection] = useState("");
  const [status, setStatus] = useState("");
  const [unresolved, setUnresolved] = useState(false);
  const matches = useMemo(() => (query.data?.[scope] ?? []).filter((endpoint) =>
    endpoint.path.toLowerCase().includes(path.trim().toLowerCase()) &&
    (!method || endpoint.method === method) &&
    (!protection || endpoint.protection === protection) &&
    (!status || endpoint.responses.some((response) => response.status === Number(status))) &&
    (!unresolved || !endpoint.responses.some(({ status }) => status >= 200 && status < 300) ||
      endpoint.responses.some(({ body, status }) => body === null && ![204, 205, 304].includes(status) && endpoint.method !== "HEAD"))
  ), [query.data, scope, path, method, protection, status, unresolved]);
  const tree = useMemo(() => buildTree(matches), [matches]);
  const endpoint = matches.find((endpoint) => endpointId(endpoint) === selection);
  const overview = selection === "/" || (!endpoint && !selection.startsWith("/"));
  const folderMethods = overview ? matches : matches.filter((candidate) => candidate.path === selection);
  const selectEndpoint = (endpoint: Endpoint) => select(endpointId(endpoint));
  const empty = query.isFetching ? "Reading source…" : query.data && scope === "registered"
    ? emptyInventory(query.data)
    : "No matching endpoints.";

  function separator(side: "left" | "right") {
    const open = side === "left" ? panes.leftOpen : panes.rightOpen;
    return <div className={open ? "resizer" : "resizer resizer-inert"} role="separator" aria-orientation="vertical"
      aria-label={side === "left" ? "Resize endpoint tree" : "Resize endpoint details"}
      aria-valuemin={side === "left" ? 160 : 220} aria-valuemax={side === "left" ? 560 : 640}
      aria-valuenow={side === "left" ? panes.leftW : panes.rightW} tabIndex={open ? 0 : -1}
      onMouseDown={open ? (event) => panes.startResize(event, side) : undefined}
      onKeyDown={open ? (event) => panes.onResizeKey(event, side) : undefined} />;
  }

  return <>
    <section className="review-overview" aria-label="Endpoint viewer overview">
      <ProjectsBackLink />
      {identity ? <ProjectIdentity project={identity} /> : <h1 className="project-name">Project {project}</h1>}
      <div className="review-header-actions endpoint-header-actions">
        {query.isFetching ? <span className="muted" role="status">Indexing working tree…</span> : query.data && (
          <span className="muted">{query.data.files} source files indexed
            {!!query.data.languages.length && ` · ${query.data.languages.join(", ")}`}
          </span>
        )}
        <button type="button" className="review-action" disabled={query.isFetching} onClick={() => void query.refetch()}>
          <RefreshCw size={16} aria-hidden="true" /> Refresh index
        </button>
      </div>
    </section>
    {query.error && <div className="error banner" role="alert">{query.error.message}</div>}
    <div className="main endpoint-layout" ref={panes.mainRef} style={{ gridTemplateColumns: panes.gridTemplateColumns }}>
      <aside className={panes.leftOpen ? "explorer-column" : "explorer-column pane-collapsed"} aria-label="Endpoint explorer">
        {panes.leftOpen ? <div className="explorer">
          <div className="explorer-sticky">
            <div className="explorer-head">
              <span>Endpoints</span><span className="spacer" />
              <span className="muted">{matches.length} matching endpoints</span>
              <button type="button" className="btn btn-icon pane-collapse" aria-label="Collapse endpoint explorer" aria-expanded onClick={panes.toggleLeft}><IconChevronLeft /></button>
            </div>
            <div className="explorer-search-row">
              <SearchInput ariaLabel="URL path" placeholder="Search paths…" value={path} onChange={setPath} />
            </div>
            <div className="endpoint-filters">
              <label>Inventory<select className="search-input" value={scope} onChange={(event) => {
                setScope(event.target.value === "unregistered" ? "unregistered" : "registered");
                select("/");
              }}>
                <option value="registered">Registered ({query.data?.registered.length ?? 0})</option>
                <option value="unregistered">Unregistered ({query.data?.unregistered.length ?? 0})</option>
              </select></label>
              <label>Method<select className="search-input" value={method} onChange={(event) => setMethod(event.target.value)}>
                <option value="">All</option>{methods.map((method) => <option key={method}>{method}</option>)}
              </select></label>
              <label>Protection<select className="search-input" value={protection} onChange={(event) => setProtection(event.target.value)}>
                <option value="">All</option>{protections.map((value) => <option key={value} value={value}>{value[0].toUpperCase() + value.slice(1)}</option>)}
              </select></label>
              <label>Response status<input className="search-input" inputMode="numeric" placeholder="Any status" value={status} onChange={(event) => setStatus(event.target.value)} /></label>
              <label className="endpoint-checkbox"><input type="checkbox" checked={unresolved} onChange={(event) => setUnresolved(event.target.checked)} /> Unresolved responses</label>
            </div>
          </div>
          <div className="explorer-list">
            {matches.length > 0 && <EndpointTree node={tree} selected={selection} onFolder={(folder) => select(folder.path)} onEndpoint={selectEndpoint} />}
          </div>
        </div> : <PaneRail label="Endpoints" count={matches.length} side="left" onExpand={panes.toggleLeft} />}
      </aside>
      {separator("left")}
      <main className="diff-pane" aria-busy={query.isFetching}>
        <div className="diff-column">
          {endpoint ? <EndpointDetails endpoint={endpoint} /> : <section className="file endpoint-document">
            <header className="file-header"><h2 className="file-path">{overview ? "Endpoint overview" : selection}</h2></header>
            {folderMethods.length > 0 ? <ul className="endpoint-method-list">
              {folderMethods.map((method) => <li className="explorer-item" key={endpointId(method)}><button className="explorer-name" onClick={() => selectEndpoint(method)}><Method endpoint={method} /> <code>{method.path}</code><span className="muted endpoint-protection">{method.protection}</span></button></li>)}
            </ul> : <p className="explorer-empty muted">{matches.length ? "This folder has no methods at its own path." : empty}</p>}
          </section>}
        </div>
      </main>
      {separator("right")}
      <aside className={panes.rightOpen ? "side-column" : "side-column pane-collapsed"} aria-label="Endpoint details">
        {panes.rightOpen ? <>
          <div className="review-summary">
            <div className="review-summary-head">
              <button type="button" className="btn btn-icon pane-collapse" aria-label="Collapse details" aria-expanded onClick={panes.toggleRight}><IconChevronRight /></button>
              <h2>Details</h2>
              <span className="spacer" />
              <span className="muted">{scope === "registered" ? "Registered routes" : "Unregistered routes"}</span>
            </div>
          </div>
          <div className="comments-panel endpoint-facts">
            {endpoint ? <EndpointFacts endpoint={endpoint} /> : <p className="muted">Static analysis of the current working tree. Network accessibility is unchecked.</p>}
            {!!query.data?.unsupported_languages.length && <p className="muted">Unsupported source languages: {query.data.unsupported_languages.join(", ")}.</p>}
            {!!query.data?.diagnostics.length && <details>
              <summary>Index diagnostics ({query.data.diagnostics.length})</summary>
              <ul>{query.data.diagnostics.map((diagnostic) => <li key={diagnostic}>{diagnostic}</li>)}</ul>
            </details>}
          </div>
        </> : <PaneRail label="Details" side="right" onExpand={panes.toggleRight} />}
      </aside>
    </div>
  </>;
}
