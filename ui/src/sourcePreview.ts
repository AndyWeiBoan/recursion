import hljs from "highlight.js/lib/common";

function formatOptions(extension: string) {
  switch (extension) {
    case "htm":
    case "html":
    case "vue":
      return {
        parser: extension === "vue" ? "vue" : "html",
        plugins: [
          import("prettier/plugins/html"),
          import("prettier/plugins/postcss"),
          import("prettier/plugins/babel"),
          import("prettier/plugins/estree"),
        ],
      };
    case "js":
    case "jsx":
    case "cjs":
    case "mjs":
    case "ts":
    case "tsx":
    case "cts":
    case "mts":
    case "json":
    case "jsonc": {
      const parser = extension.startsWith("json") ? extension : extension.endsWith("ts") || extension === "tsx" ? "babel-ts" : "babel";
      return { parser, plugins: [import("prettier/plugins/babel"), import("prettier/plugins/estree")] };
    }
    case "css":
    case "less":
    case "scss":
      return { parser: extension, plugins: [import("prettier/plugins/postcss")] };
    case "md":
    case "markdown":
    case "mdx":
      return { parser: extension === "mdx" ? "mdx" : "markdown", plugins: [import("prettier/plugins/markdown")] };
    case "yaml":
    case "yml":
      return { parser: "yaml", plugins: [import("prettier/plugins/yaml")] };
    case "graphql":
    case "gql":
      return { parser: "graphql", plugins: [import("prettier/plugins/graphql")] };
  }
}

const languageAliases: Record<string, string> = {
  cjs: "javascript", mjs: "javascript", mts: "typescript", cts: "typescript",
  vue: "xml", xhtml: "xml", jsonc: "json", mdx: "markdown", gql: "graphql",
  zsh: "bash", zshrc: "bash", bashrc: "bash", env: "ini", conf: "ini", patch: "diff",
};

/** Format a display copy, then highlight it. A parser failure leaves the source readable. */
export async function prepareSource(text: string, name: string): Promise<{ text: string; html?: string }> {
  const file = name.split("/").pop()?.toLowerCase() ?? "";
  const extension = file.slice(file.lastIndexOf(".") + 1);
  const language = Object.prototype.hasOwnProperty.call(languageAliases, extension) ? languageAliases[extension] : extension;
  // The preview also handles large generated files. Avoid blocking the UI parsing them.
  if (text.length > 200_000) return { text };
  let formatted = text;
  try {
    if (extension === "svg" || extension === "xml" || extension === "xhtml") {
      const { default: formatXml } = await import("xml-formatter");
      formatted = formatXml(text, { indentation: "  ", lineSeparator: "\n", collapseContent: true });
    } else {
      const options = formatOptions(extension);
      if (options) {
        const [{ format }, plugins] = await Promise.all([import("prettier/standalone"), Promise.all(options.plugins)]);
        formatted = await format(text, { parser: options.parser, plugins, printWidth: 88 });
      }
    }
  } catch {
    // Incomplete snippets and unsupported syntax still display their original text.
  }
  const grammar = hljs.getLanguage(language);
  if (!grammar || grammar.name === "Plain text") return { text: formatted };
  return { text: formatted, html: hljs.highlight(formatted, { language, ignoreIllegals: true }).value };
}
