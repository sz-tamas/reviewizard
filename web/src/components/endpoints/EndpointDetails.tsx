import { Fragment, useEffect, useState } from "react";
import { useLangFor } from "../../preferences/langMap";
import { useTheme } from "../../preferences/theme";
import { tokenize, type Token } from "../../rendering/highlight";
import type { Endpoint, EndpointResponse } from "../../api/endpointTypes";
import { Method } from "./EndpointTree";

function CodeBlock({ code, file, response = false, className }: {
  code: string;
  file: string;
  response?: boolean;
  className?: string;
}) {
  const sourceLanguage = useLangFor(file);
  const theme = useTheme();
  const jsonPrefix = response ? /^JSON (?=[{\[])/.exec(code)?.[0] ?? "" : "";
  let language = jsonPrefix ? "json" : sourceLanguage;
  if (response && !jsonPrefix && /^[\[{]/.test(code.trimStart())) {
    try {
      JSON.parse(code);
      language = "json";
    } catch {
      // Source expressions can contain variables or language-specific literals.
    }
  }
  const text = code.slice(jsonPrefix.length);
  const [result, setResult] = useState<{ lines: Token[][] | null; text: string; language: string; theme: typeof theme }>();

  useEffect(() => {
    if (!language || !text) return;
    let current = true;
    void tokenize(text, language, theme).then((lines) => {
      if (current) setResult({ lines, text, language, theme });
    });
    return () => { current = false; };
  }, [text, language, theme]);

  const lines = result?.text === text && result.language === language && result.theme === theme ? result.lines : null;
  return <pre className={className}><code>{lines ? <>
    {jsonPrefix}
    {lines.map((line, index) => <Fragment key={index}>
      {index > 0 && "\n"}
      {line.map((token, column) => <span key={column} style={{ color: token.color }}>{token.content}</span>)}
    </Fragment>)}
  </> : code}</code></pre>;
}

function ResponseList({ responses }: { responses: EndpointResponse[] }) {
  if (!responses.length) return <p className="muted">Unknown</p>;
  return <ul className="endpoint-responses">
    {responses.map((response, index) => <li key={index}>
      <strong>{response.status}</strong> <span className="muted">{response.evidence}</span>
      {response.message && <p>{response.message}</p>}
      {response.body === null ? <p className="muted">Response structure unresolved</p>
        : <CodeBlock code={response.body} file={response.source.file} response />}
      <small>{response.source.file}:{response.source.line}</small>
    </li>)}
  </ul>;
}

export function EndpointDetails({ endpoint }: { endpoint: Endpoint }) {
  return <article className="file endpoint-document">
    <header className="file-header"><Method endpoint={endpoint} /> <h2 className="file-path">{endpoint.path}</h2></header>
    <div className="endpoint-document-body">
      {endpoint.description && <p>{endpoint.description}</p>}
      <section><h3>Success responses</h3><ResponseList responses={endpoint.responses.filter(({ status }) => status >= 200 && status < 300)} /></section>
      <section><h3>Error responses</h3><ResponseList responses={endpoint.responses.filter(({ status }) => status >= 400)} /></section>
      {endpoint.responses.some(({ status }) => status < 200 || (status >= 300 && status < 400)) && <section>
        <h3>Other responses</h3><ResponseList responses={endpoint.responses.filter(({ status }) => status < 200 || (status >= 300 && status < 400))} />
      </section>}
      <section>
        <h3>Handler source</h3>
        {endpoint.source ? <>
          <p className="muted"><code>{endpoint.source.file}:{endpoint.source.line}</code></p>
          <CodeBlock className="endpoint-source" code={endpoint.code} file={endpoint.source.file} />
        </> : <p>Source unresolved for <code>{endpoint.handler}</code>.</p>}
      </section>
    </div>
  </article>;
}

export function EndpointFacts({ endpoint }: { endpoint: Endpoint }) {
  return <>
    <section>
      <h3>Protection</h3>
      <p className="endpoint-protection">{endpoint.protection}</p>
    </section>
    <Fact title="Authorization" items={endpoint.authorization} />
    <Fact title="Path and query parameters" items={endpoint.request.filter(isParameter)} />
    <Fact title="Request headers" items={endpoint.request.filter(isHeader)} />
    <Fact title="Request body" items={endpoint.request.filter(isBody)} />
    <Fact title="Other request inputs" items={endpoint.request.filter((item) => !isParameter(item) && !isHeader(item) && !isBody(item))} />
    <Fact title="Validation" items={endpoint.validation} />
    <Fact title="Middleware" items={endpoint.middleware} />
    <Fact title="Error handling" items={endpoint.errors} />
    <section>
      <h3>Registration</h3>
      <p><code>{endpoint.registration.file}:{endpoint.registration.line}</code></p>
    </section>
  </>;
}

function isParameter(item: string) {
  return item.startsWith("Path parameter:") || /(?:^|::\s*)(?:Path|Query)\s*</.test(item);
}

function isHeader(item: string) {
  return /^(?:Content-Type:|Reads header:)|(?:^|::\s*)(?:TypedHeader|HeaderMap)\b/.test(item);
}

function isBody(item: string) {
  return /^(?:\w+\s*::\s*)*(?:Json|CompatJson|Form|Multipart|Bytes|String)\b/.test(item);
}

function Fact({ title, items }: { title: string; items: string[] }) {
  return <section><h3>{title}</h3>
    {items.length ? <ul>{items.map((item, index) => <li key={index}><code>{item}</code></li>)}</ul> : <p className="muted">No evidence found</p>}
  </section>;
}
