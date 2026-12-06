import { Folder } from "lucide-react";
import type { Project } from "../api/types";

export function ProjectIdentity({ project, onSelect, selected }: {
  project: Pick<Project, "name" | "path">;
  onSelect?: () => void;
  selected?: boolean;
}) {
  return <div className="project-card-identity">
    <Folder className="project-folder-icon" size={34} aria-hidden="true" />
    <div className="project-card-description">
      {onSelect
        ? <button type="button" className="project-name" onClick={onSelect} aria-pressed={selected}>{project.name}</button>
        : <h1 className="project-name">{project.name}</h1>}
      <p className="project-path" title={project.path}>{project.path}</p>
    </div>
  </div>;
}
