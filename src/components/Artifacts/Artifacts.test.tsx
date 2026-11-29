import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { artifactsApi, boardApi, type SessionArtifact } from "../../services/tauri";
import Artifacts from "./index";

vi.mock("../../services/tauri", () => ({
  artifactsApi: { listGlobal: vi.fn() },
  boardApi: { listTodos: vi.fn() },
  openPath: vi.fn(),
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (k: string) => k }),
}));

const ARTIFACTS: SessionArtifact[] = [
  {
    id: "a1",
    session_id: "s1",
    name: "report.md",
    artifact_type: "report",
    uri: null,
    content_summary: "Quarterly analysis",
    source_tool: "app_control",
    metadata_json: JSON.stringify({ todo_id: "t1" }),
    created_at: "2026-11-29T10:00:00.000Z",
  },
  {
    id: "a2",
    session_id: "s1",
    name: "shot.png",
    artifact_type: "image",
    uri: "C:\\shots\\shot.png",
    content_summary: "Screenshot of the panel",
    source_tool: "app_control",
    created_at: "2026-11-29T11:00:00.000Z",
  },
];

describe("Artifacts panel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(artifactsApi.listGlobal).mockResolvedValue(ARTIFACTS);
    vi.mocked(boardApi.listTodos).mockResolvedValue([
      { id: "t1", title: "Build artifacts panel" } as never,
    ]);
  });

  it("lists artifacts with type badges and the linked todo title", async () => {
    const { container } = render(<Artifacts />);
    await waitFor(() => expect(screen.getByText("report.md")).toBeTruthy());
    expect(screen.getByText("shot.png")).toBeTruthy();
    // metadata todo_id resolves to the todo title
    expect(screen.getByText(/Build artifacts panel/)).toBeTruthy();
    // type badge uses the i18n key (mocked t returns the key)
    expect(container.querySelector(".artifact-type")?.textContent).toBe("artifacts.type.report");
  });

  it("filters by artifact type via chips", async () => {
    render(<Artifacts />);
    await waitFor(() => expect(screen.getByText("report.md")).toBeTruthy());
    fireEvent.click(screen.getByRole("tab", { name: "artifacts.type.image" }));
    expect(screen.queryByText("report.md")).toBeNull();
    expect(screen.getByText("shot.png")).toBeTruthy();
  });

  it("narrows results with the search box", async () => {
    render(<Artifacts />);
    await waitFor(() => expect(screen.getByText("report.md")).toBeTruthy());
    const search = screen.getByLabelText("artifacts.searchPlaceholder");
    fireEvent.change(search, { target: { value: "shot" } });
    expect(screen.queryByText("report.md")).toBeNull();
    expect(screen.getByText("shot.png")).toBeTruthy();
    fireEvent.change(search, { target: { value: "no-such-thing" } });
    await waitFor(() => expect(screen.getByText("artifacts.noResults")).toBeTruthy());
  });

  it("shows the empty state when there are no artifacts at all", async () => {
    vi.mocked(artifactsApi.listGlobal).mockResolvedValue([]);
    render(<Artifacts />);
    await waitFor(() => expect(screen.getByText("artifacts.empty")).toBeTruthy());
    expect(screen.queryByText("artifacts.noResults")).toBeNull();
  });

  it("reloads on refresh", async () => {
    render(<Artifacts />);
    await waitFor(() => expect(screen.getByText("report.md")).toBeTruthy());
    fireEvent.click(screen.getByRole("button", { name: "artifacts.refresh" }));
    await waitFor(() => expect(artifactsApi.listGlobal).toHaveBeenCalledTimes(2));
  });
});
