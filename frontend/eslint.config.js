import js from "@eslint/js";
import jsxA11y from "eslint-plugin-jsx-a11y";
import reactHooks from "eslint-plugin-react-hooks";
import globals from "globals";
import tseslint from "typescript-eslint";

// Markup is inserted in exactly one place: `src/components/FormattedText.tsx`, which takes
// the server's sanitised `SafeHtml` and places it as element content (see docs/PAGES.md).
const UNESCAPED_HTML = [
  {
    selector: "JSXAttribute[name.name='dangerouslySetInnerHTML']",
    message: "dangerouslySetInnerHTML is forbidden: render untrusted strings as text (sanitised markup goes through <FormattedText>).",
  },
  {
    selector: "Property[key.name='dangerouslySetInnerHTML']",
    message: "dangerouslySetInnerHTML is forbidden: render untrusted strings as text (sanitised markup goes through <FormattedText>).",
  },
];
const ASSIGNED_HTML = {
  selector: "AssignmentExpression > MemberExpression.left[property.name=/^(innerHTML|outerHTML)$/]",
  message: "Assigning HTML strings is forbidden: render untrusted strings as text.",
};

// Every user-facing string comes from the interface catalogue (`t("id")`, docs/guide/translators.md):
// text in JSX, and the attributes and props that carry text, may not be written as literals.
const LETTER = /\p{L}/u;
// Words that are the same in every language (the product's name).
const SAME_IN_EVERY_LANGUAGE = new Set(["Corlith"]);
const TEXT_ATTRIBUTE =
  /^(aria-label|aria-description|aria-placeholder|aria-roledescription|aria-valuetext|title|placeholder|alt|label|description|heading|legend|caption|summary|help|hint|emptyText|empty|message|text|confirmLabel|cancelLabel|submitLabel|busyLabel)$/;

function literalTexts(node) {
  if (node === null || node === undefined) {
    return [];
  }
  switch (node.type) {
    case "Literal":
      return typeof node.value === "string" ? [{ node, text: node.value }] : [];
    case "TemplateLiteral":
      return node.quasis.map((quasi) => ({ node, text: quasi.value.cooked ?? "" }));
    case "ConditionalExpression":
      return [...literalTexts(node.consequent), ...literalTexts(node.alternate)];
    case "LogicalExpression":
      return literalTexts(node.right);
    default:
      return [];
  }
}

function isUserText(text) {
  return LETTER.test(text) && !SAME_IN_EVERY_LANGUAGE.has(text.trim());
}

const noLiteralText = {
  meta: {
    type: "problem",
    schema: [],
    messages: {
      text: "User-facing text must come from the interface catalogue: t(\"<id>\") (docs/guide/translators.md).",
    },
  },
  create(context) {
    const report = (node) => context.report({ node, messageId: "text" });
    return {
      JSXText(node) {
        if (isUserText(node.value)) {
          report(node);
        }
      },
      JSXExpressionContainer(node) {
        const inChildren = node.parent.type === "JSXElement" || node.parent.type === "JSXFragment";
        const inTextAttribute =
          node.parent.type === "JSXAttribute" && TEXT_ATTRIBUTE.test(String(node.parent.name.name));
        if (inChildren || inTextAttribute) {
          for (const literal of literalTexts(node.expression)) {
            if (isUserText(literal.text)) {
              report(literal.node);
            }
          }
        }
      },
      // `{ label: "Title" }`: text kept in objects and passed to components later.
      Property(node) {
        const key = node.key.type === "Identifier" ? node.key.name : node.key.type === "Literal" ? String(node.key.value) : "";
        if (!node.computed && TEXT_ATTRIBUTE.test(key)) {
          for (const literal of literalTexts(node.value)) {
            if (isUserText(literal.text)) {
              report(literal.node);
            }
          }
        }
      },
      JSXAttribute(node) {
        if (
          TEXT_ATTRIBUTE.test(String(node.name.name)) &&
          node.value?.type === "Literal" &&
          typeof node.value.value === "string" &&
          isUserText(node.value.value)
        ) {
          report(node.value);
        }
      },
    };
  },
};

// Files whose text is not in the catalogue yet (docs/ROADMAP.md, open items). Each name here is
// a file still to convert: a converted file is removed, never added back.
export const UNCONVERTED_FILES = [];

export default tseslint.config(
  { ignores: ["coverage/", "playwright-report/", "test-results/", "../public/build/", "../public/ssr/", "../public/demo/"] },
  js.configs.recommended,
  ...tseslint.configs.strictTypeChecked,
  {
    languageOptions: {
      parserOptions: {
        projectService: true,
        tsconfigRootDir: import.meta.dirname,
      },
      globals: { ...globals.browser, ...globals.node },
    },
  },
  {
    files: ["**/*.{ts,tsx}"],
    plugins: { "react-hooks": reactHooks, "jsx-a11y": jsxA11y, corlith: { rules: { "no-literal-text": noLiteralText } } },
    rules: {
      "corlith/no-literal-text": "error",
      ...reactHooks.configs.recommended.rules,
      ...jsxA11y.flatConfigs.strict.rules,
      "@typescript-eslint/no-explicit-any": "error",
      "@typescript-eslint/no-non-null-assertion": "error",
      "@typescript-eslint/restrict-template-expressions": ["error", { allowNumber: true }],
      "@typescript-eslint/consistent-type-imports": "error",
      // Plugin documents and user content are untrusted: never render strings as HTML.
      "no-restricted-syntax": ["error", ...UNESCAPED_HTML, ASSIGNED_HTML],
      "no-restricted-globals": [
        "error",
        { name: "confirm", message: "Use <ConfirmDialog> instead of window.confirm." },
      ],
      "no-restricted-properties": [
        "error",
        { object: "window", property: "confirm", message: "Use <ConfirmDialog> instead." },
      ],
    },
  },
  {
    // The one component that places sanitised markup (and nothing else) into the page.
    files: ["src/components/FormattedText.tsx"],
    rules: {
      "no-restricted-syntax": ["error", ASSIGNED_HTML],
    },
  },
  {
    // Drawn in the Page Designer's frame: the global `document` and `window` are the editor's, and
    // its DOM classes are not those of the frame's elements (docs/PAGES.md, "Designer").
    files: ["src/design/canvas/{CanvasPart,Overlay,Shell,draw}.tsx", "src/design/canvas/geometry.ts", "src/design/move/WidthEdge.tsx", "src/components/{CompositionView,RunEditor}.tsx", "src/components/parts/**/*.{ts,tsx}"],
    // Tests of them run in the one document there is.
    ignores: ["**/*.test.{ts,tsx}"],
    rules: {
      "no-restricted-globals": ["error", ...["document", "window"].map((name) => ({ name, message: "Drawn in the designer's frame: use the element's ownerDocument and its defaultView." }))],
      "no-restricted-syntax": ["error", ...UNESCAPED_HTML, ASSIGNED_HTML, { selector: "BinaryExpression[operator='instanceof'][right.name=/^(Node|Text|Element|HTML.*Element|SVG.*Element)$/]", message: "Drawn in the designer's frame, whose classes are its own: compare nodeType or tagName." }],
    },
  },
  {
    files: ["**/*.test.{ts,tsx}", "src/test/**", "e2e/**"],
    rules: {
      "@typescript-eslint/no-non-null-assertion": "off",
      // Tests write the English they expect to see.
      "corlith/no-literal-text": "off",
    },
  },
  // `CORLITH_LINT_ALL=1 npx eslint <files>` checks files on the list too (while converting them).
  ...(UNCONVERTED_FILES.length > 0 && process.env.CORLITH_LINT_ALL === undefined
    ? [{ files: UNCONVERTED_FILES, rules: { "corlith/no-literal-text": "off" } }]
    : []),
  {
    files: ["**/*.js"],
    ...tseslint.configs.disableTypeChecked,
  },
);
