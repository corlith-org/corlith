import "./styles/tokens.css";
import "./styles/app.css";
import { boot } from "./app";

boot().catch((error: unknown) => {
  console.error(error);
  // Nothing was drawn: what the server wrote below the empty page need not wait any longer.
  document.querySelector(".page-waiting")?.classList.add("page-waiting--now");
});
