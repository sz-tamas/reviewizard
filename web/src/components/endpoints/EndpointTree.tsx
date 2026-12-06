import { useState } from "react";
import { ChevronRight, CircleHelp, Folder, GitFork, LockKeyhole, LockKeyholeOpen, ShieldAlert } from "lucide-react";
import { FileTypeIcon, fileTypeForPath } from "../FileTypeIcon";
import type { Endpoint } from "../../api/endpointTypes";

export interface PathNode {
  name: string;
  path: string;
  children: Map<string, PathNode>;
  methods: Endpoint[];
}

export function endpointId(endpoint: Endpoint) {
  const { method, path, registration, handler } = endpoint;
  return JSON.stringify([method, path, registration.file, registration.line, handler]);
}

export function buildTree(endpoints: Endpoint[]): PathNode {
  const root: PathNode = { name: "API", path: "/", children: new Map(), methods: [] };
  for (const endpoint of endpoints) {
    let node = root;
    let path = "";
    for (const segment of endpoint.path.slice(1).split("/")) {
      if (endpoint.path === "/") break;
      path += "/" + segment;
      let child = node.children.get(segment);
      if (!child) {
        child = { name: segment || "/", path, children: new Map(), methods: [] };
        node.children.set(segment, child);
      }
      node = child;
    }
    node.methods.push(endpoint);
  }
  return root;
}

interface Props {
  node: PathNode;
  selected: string;
  onFolder: (node: PathNode) => void;
  onEndpoint: (endpoint: Endpoint) => void;
}

const protectionLabels = {
  public: "Public",
  authenticated: "Protected · authentication required",
  restricted: "Protected · restricted access",
  conditional: "Conditional protection",
  unknown: "Protection unknown",
  mixed: "Mixed protection",
} as const;

const protectionIcons = {
  public: LockKeyholeOpen,
  authenticated: LockKeyhole,
  restricted: LockKeyhole,
  conditional: ShieldAlert,
  unknown: CircleHelp,
  mixed: GitFork,
};

function Protection({ methods }: { methods: Endpoint[] }) {
  const states = [...new Set(methods.map((endpoint) => endpoint.protection))];
  const hasOnlyProtectedMethods = states.every((state) => state === "authenticated" || state === "restricted");
  const state = states.length === 1 ? states[0] : hasOnlyProtectedMethods ? "restricted" : "mixed";
  const Icon = protectionIcons[state];
  const label = states.length === 1 ? protectionLabels[state] : hasOnlyProtectedMethods ? "Protected" : protectionLabels.mixed;
  const title = states.length === 1 ? label : methods.map((endpoint) => `${endpoint.method}: ${protectionLabels[endpoint.protection]}`).join("\n");
  return <span className="endpoint-protection-icon" data-protection={state} role="img" aria-label={label} title={title}>
    <Icon size={14} aria-hidden="true" />
  </span>;
}

export function EndpointTree({ node, selected, onFolder, onEndpoint }: Props) {
  const isEndpoint = node.methods.length > 0;
  const [expanded, setExpanded] = useState<boolean>();
  const open = expanded ?? !isEndpoint;
  return <>
    <div className={`tree-row tree-dir explorer-item${selected === node.path ? " active" : ""}`}>
      <button type="button" className="endpoint-tree-toggle" aria-label={`${open ? "Collapse" : "Expand"} ${node.name}`} aria-expanded={open} onClick={() => setExpanded(!open)}>
        <ChevronRight size={10} className={`tree-chevron chevron${open ? " open" : ""}`} aria-hidden="true" />
      </button>
      <button type="button" className="explorer-name" aria-pressed={selected === node.path} onClick={() => {
        onFolder(node);
        if (isEndpoint) setExpanded(true);
      }}>
        {!isEndpoint && <Folder className="endpoint-folder-icon" size={14} aria-hidden="true" />}
        <span className="tree-folder">{node.name}</span>
      </button>
      {isEndpoint && <Protection methods={node.methods} />}
    </div>
    {open && <ul className="endpoint-tree-children">
      {node.methods.map((endpoint) => <li className={`tree-row explorer-item endpoint-tree-method${selected === endpointId(endpoint) ? " active" : ""}`} key={endpointId(endpoint)}>
        <button type="button" className="explorer-name" aria-pressed={selected === endpointId(endpoint)} onClick={() => onEndpoint(endpoint)}>
          <Method endpoint={endpoint} />
        </button>
        <Protection methods={[endpoint]} />
      </li>)}
      {Array.from(node.children.values(), (child) => <li key={child.path}>
        <EndpointTree node={child} selected={selected} onFolder={onFolder} onEndpoint={onEndpoint} />
      </li>)}
    </ul>}
  </>;
}

export function Method({ endpoint }: { endpoint: Endpoint }) {
  const source = endpoint.source?.file ?? endpoint.registration.file;
  const { language } = fileTypeForPath(source);
  return <span className="endpoint-method-label">
    <span role="img" aria-label={language ?? "Source file"} title={language ?? source}><FileTypeIcon path={source} /></span>
    <span className="endpoint-method" data-method={endpoint.method}>{endpoint.method}</span>
  </span>;
}
