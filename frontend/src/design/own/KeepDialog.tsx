/** The name and the category of what is kept, when it is kept and when it gets another. */
import { useId, useState, useSyncExternalStore } from "react";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { TextInput } from "../../components/inputs";
import { useT } from "../../hooks/useMessages";
import type { OwnDesk } from "./desk";

export interface KeepDialogProps {
  desk: OwnDesk;
  title: string;
  help: string;
  confirm: string;
  start: { name: string; category: string };
  /** Whether it is done; the dialog stays open where it was refused. */
  onKeep: (name: string, category: string) => Promise<boolean>;
  onClose: () => void;
}

export function KeepDialog({ desk, title, help, confirm, start, onKeep, onClose }: KeepDialogProps) {
  const t = useT();
  const id = useId();
  const { list, busy, problem } = useSyncExternalStore(desk.subscribe, desk.get);
  const [name, setName] = useState(start.name);
  const [category, setCategory] = useState(start.category);
  const categories = [...new Set((list ?? []).flatMap((own) => (own.category === "" ? [] : [own.category])))];
  const keep = () => {
    void onKeep(name, category).then((done) => {
      if (done) {
        onClose();
      }
    });
  };
  return (
    <Dialog
      open
      title={title}
      describedBy={`${id}-help`}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>{t("common-cancel")}</Button>
          <Button variant="primary" type="submit" form={`${id}-form`} disabled={busy || name.trim() === ""}>{confirm}</Button>
        </>
      }
    >
      <form id={`${id}-form`} className="design-keep" onSubmit={(event) => { event.preventDefault(); keep(); }}>
        <p id={`${id}-help`}>{help}</p>
        <label htmlFor={`${id}-name`}>{t("admin-design-own-name")}</label>
        <TextInput id={`${id}-name`} value={name} maxLength={80} required onValueChange={setName} />
        <label htmlFor={`${id}-category`}>{t("admin-design-own-category")}</label>
        <TextInput id={`${id}-category`} value={category} maxLength={80} list={`${id}-categories`} onValueChange={setCategory} />
        <datalist id={`${id}-categories`}>{categories.map((one) => <option key={one} value={one} />)}</datalist>
        {problem !== null && <p role="alert" className="design-own__problem">{problem}</p>}
      </form>
    </Dialog>
  );
}
