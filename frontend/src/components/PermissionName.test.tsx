import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { renderWithPage } from "../test/harness";
import { PermissionName } from "./PermissionName";

describe("PermissionName", () => {
  it("shows the title and the key, and nothing more when the title is as declared", () => {
    renderWithPage(
      <PermissionName permission={{ id: "content.article.create", title: "Create articles", declared_title: "Create articles" }} />,
      {},
    );
    expect(screen.getByText("Create articles")).toBeInTheDocument();
    expect(screen.getByText("content.article.create").tagName).toBe("CODE");
    expect(screen.queryByText(/Declared as/)).not.toBeInTheDocument();
  });

  it("shows the declared title beside a retitled one", () => {
    renderWithPage(
      <PermissionName permission={{ id: "plugin.administer", title: "View public pages", declared_title: "Administer plugins" }} />,
      {},
    );
    expect(screen.getByText("View public pages")).toBeInTheDocument();
    expect(screen.getByText("plugin.administer")).toBeInTheDocument();
    expect(screen.getByText("Declared as “Administer plugins”")).toBeInTheDocument();
  });
});
