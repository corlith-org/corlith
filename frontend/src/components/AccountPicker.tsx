import { useEffect, useState } from "react";
import { useT } from "../hooks/useMessages";
import { PLUGIN_ACCOUNTS_URL } from "../lib/routes";
import { getJson } from "../lib/stream";
import type { ControlProps } from "./Field";
import { Button } from "./Button";
import { SEARCH_DELAY } from "./ReferencePicker";

interface Found {
  id: string;
  name: string;
}

async function find(query: Record<string, string>, signal: AbortSignal): Promise<Found[]> {
  const answer = await getJson(`${PLUGIN_ACCOUNTS_URL}?${new URLSearchParams(query).toString()}`, signal);
  const items = (answer as { items?: unknown }).items;
  return Array.isArray(items) ? (items as Found[]) : [];
}

/** Choose one account of the site for a package's setting; the setting keeps its id. */
export function AccountPicker({ value, onChange, control }: { value: string; onChange: (value: string) => void; control: ControlProps }) {
  const t = useT();
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<Found[]>([]);
  const [chosen, setChosen] = useState<Found | null>(null);
  const term = query.trim();
  useEffect(() => {
    if (value === "" || chosen?.id === value) {
      return;
    }
    const controller = new AbortController();
    find({ id: value }, controller.signal)
      .then((items) => {
        setChosen(items[0] ?? null);
      })
      .catch(() => undefined);
    return () => {
      controller.abort();
    };
  }, [value, chosen]);
  useEffect(() => {
    if (term === "") {
      return;
    }
    const controller = new AbortController();
    const timer = setTimeout(() => {
      find({ q: term }, controller.signal)
        .then(setFound)
        .catch(() => undefined);
    }, SEARCH_DELAY);
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  }, [term]);
  return (
    <div className="picker">
      <p>{value === "" ? t("admin-parts-account-none") : chosen?.id === value ? chosen.name : value}</p>
      <input
        {...control}
        type="search"
        autoComplete="off"
        placeholder={t("admin-parts-account-search")}
        value={query}
        onChange={(event) => {
          setQuery(event.target.value);
        }}
      />
      {term !== "" && (
        <ul className="picker__results">
          {found.map((account) => (
            <li key={account.id}>
              <Button
                onClick={() => {
                  setChosen(account);
                  onChange(account.id);
                  setQuery("");
                }}
              >
                {account.name}
              </Button>
            </li>
          ))}
        </ul>
      )}
      {value !== "" && (
        <Button
          onClick={() => {
            onChange("");
          }}
        >
          {t("admin-parts-account-clear")}
        </Button>
      )}
    </div>
  );
}
