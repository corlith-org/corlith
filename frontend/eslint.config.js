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

export default tseslint.config(
  { ignores: ["coverage/", "playwright-report/", "test-results/", "../public/build/", "../public/ssr/"] },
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
    plugins: { "react-hooks": reactHooks, "jsx-a11y": jsxA11y },
    rules: {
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
    files: ["**/*.test.{ts,tsx}", "src/test/**", "e2e/**"],
    rules: {
      "@typescript-eslint/no-non-null-assertion": "off",
    },
  },
  {
    files: ["**/*.js"],
    ...tseslint.configs.disableTypeChecked,
  },
);
