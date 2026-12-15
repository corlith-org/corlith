import type { PageFlash, SharedProps } from "./contract";

// Teach the Inertia client the shape of our shared props, page-level flash data and
// validation errors (docs/PAGES.md: one message per field).
declare module "@inertiajs/core" {
  export interface InertiaConfig {
    errorValueType: string;
    flashDataType: PageFlash;
    sharedPageProps: SharedProps;
  }
}
