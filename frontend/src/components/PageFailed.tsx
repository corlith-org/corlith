import { Component, type ReactNode } from "react";
import { useT } from "../hooks/useMessages";
import { useCurrentUrl } from "../hooks/useShared";
import { Button } from "./Button";
import { Notice } from "./display";

/** Stands where a page did not load or could not be drawn: what is wrong, and a way to try again. */
export function PageFailed() {
  const t = useT();
  return (
    <Notice level="error" title={t("app-page-failed-title")}>
      <p>{t("app-page-failed-body")}</p>
      <Button
        variant="primary"
        onClick={() => {
          window.location.reload();
        }}
      >
        {t("app-page-failed-retry")}
      </Button>
    </Notice>
  );
}

interface BoundaryProps {
  children: ReactNode;
  /** What is shown instead of `children` once they fail. */
  instead: ReactNode;
  /** Another one tries `children` again. */
  of?: string;
}

interface BoundaryState {
  of: string | undefined;
  failed: boolean;
}

/** Without one, React takes the whole page away when any part of it fails. */
export class Boundary extends Component<BoundaryProps, BoundaryState> {
  override state: BoundaryState = { of: this.props.of, failed: false };

  static getDerivedStateFromProps(props: BoundaryProps, state: BoundaryState): BoundaryState | null {
    return props.of === state.of ? null : { of: props.of, failed: false };
  }

  static getDerivedStateFromError(): Partial<BoundaryState> {
    return { failed: true };
  }

  override render() {
    return this.state.failed ? this.props.instead : this.props.children;
  }
}

/** Around the page in its layout, whose navigation stays when the page fails. */
export function PageBoundary({ children }: { children: ReactNode }) {
  return (
    <Boundary of={useCurrentUrl()} instead={<PageFailed />}>
      {children}
    </Boundary>
  );
}
