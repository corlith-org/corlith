// The canvas's compiler, for `typescript.rs`: designs on standard input, what it makes of them on
// standard output. Node reads the TypeScript as it is (its types are only left out).
import { readFileSync } from "node:fs";
import { compile, Refusal } from "../../../frontend/src/design/compile/compile.ts";

const answer = ({ design, devices }) => {
  try {
    return compile(design, devices);
  } catch (error) {
    if (error instanceof Refusal) return { refused: true };
    throw error;
  }
};
process.stdout.write(JSON.stringify(JSON.parse(readFileSync(0, "utf8")).map(answer)));
