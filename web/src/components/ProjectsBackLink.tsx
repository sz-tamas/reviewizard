import { ChevronLeft } from "lucide-react";

export function ProjectsBackLink() {
  return (
    <a className="projects-back-link" href="/" aria-label="Back to projects" title="Back to projects">
      <ChevronLeft size={20} aria-hidden="true" />
    </a>
  );
}
