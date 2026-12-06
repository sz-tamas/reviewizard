import { createRoute, Link } from "@tanstack/react-router";
import { rootRoute } from "./__root";
import { AppHeader } from "../components/AppHeader";
import { EndpointViewer } from "../components/endpoints/EndpointViewer";

export const endpointsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/endpoints",
  validateSearch: (search: Record<string, unknown>): { project?: number } => {
    const id = Number(search.project);
    return { project: Number.isSafeInteger(id) && id > 0 ? id : undefined };
  },
  component: EndpointPage,
});

function EndpointPage() {
  const { project } = endpointsRoute.useSearch();
  return <div className="app review-page endpoint-page">
    <AppHeader />
    {project ? <EndpointViewer key={project} project={project} /> : <main className="empty">
      <h1>Choose a project</h1>
      <Link className="project-primary" to="/projects">Open Projects</Link>
    </main>}
  </div>;
}
