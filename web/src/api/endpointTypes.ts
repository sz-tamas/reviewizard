export interface SourceLocation {
  file: string;
  line: number;
}

export interface EndpointResponse {
  status: number;
  evidence: "explicit" | "inferred";
  body: string | null;
  message: string | null;
  source: SourceLocation;
}

export interface Endpoint {
  method: string;
  path: string;
  handler: string;
  registration: SourceLocation;
  source: SourceLocation | null;
  description: string;
  code: string;
  request: string[];
  validation: string[];
  authorization: string[];
  protection: "public" | "authenticated" | "restricted" | "conditional" | "unknown";
  middleware: string[];
  errors: string[];
  responses: EndpointResponse[];
}

export interface EndpointInventory {
  registered: Endpoint[];
  unregistered: Endpoint[];
  diagnostics: string[];
  files: number;
  languages: string[];
  unsupported_languages: string[];
  status: "ready" | "unsupported_language" | "no_endpoints" | "no_source_files";
}
