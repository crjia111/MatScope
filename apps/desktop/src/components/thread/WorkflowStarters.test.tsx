import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { WORKFLOW_STARTERS, WorkflowStarters } from "./WorkflowStarters";

describe("WorkflowStarters", () => {
  it("renders the four materials research starter workflows", () => {
    render(<WorkflowStarters onPick={() => {}} />);
    // Titles are i18n-translated (session:starters.<id>.title); WORKFLOW_STARTERS
    // itself no longer carries display copy, only ids/prompts — assert the
    // rendered English text directly.
    expect(screen.getByText("Generate and calculate structures")).toBeInTheDocument();
    expect(screen.getByText("Search the literature")).toBeInTheDocument();
    expect(screen.getByText("Query materials databases")).toBeInTheDocument();
    expect(screen.getByText("Run a materials research workflow")).toBeInTheDocument();
    expect(WORKFLOW_STARTERS).toHaveLength(4);
  });

  it("sends the full-workflow prompt on click", async () => {
    const onPick = vi.fn();
    render(<WorkflowStarters onPick={onPick} />);
    await userEvent.click(screen.getByText("Generate and calculate structures"));
    await waitFor(() => expect(onPick).toHaveBeenCalledWith(expect.stringContaining("crystal-generation")));
    expect(onPick.mock.calls[0][0]).toContain("structure-optimization");
  });

  it("sends the literature search prompt", async () => {
    const onPick = vi.fn();
    render(<WorkflowStarters onPick={onPick} />);

    await userEvent.click(screen.getByText("Search the literature"));
    await waitFor(() => expect(onPick).toHaveBeenCalledTimes(1));
    expect(onPick.mock.calls[0][0]).toContain("literature-search");
  });
});
