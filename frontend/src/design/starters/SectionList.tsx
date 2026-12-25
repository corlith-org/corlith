/** The ready-made sections by group, each as it looks here: a press puts one below what is selected, dragging puts it anywhere. */
import { useSyncExternalStore } from "react";
import { useT } from "../../hooks/useMessages";
import { useDesignActions } from "../move/actions";
import { dragParts, wasDragged, type DropTargets } from "../move/drag";
import type { Place } from "../../types/design";
import type { StarterDesk } from "./desk";
import { SECTION_GROUPS } from "./list";
import type { Starter } from "./make";
import { StarterPicture, type PictureSettings } from "./StarterPicture";

/** `text` as it is searched: without case and accents. */
export const plain = (text: string) => text.toLocaleLowerCase().normalize("NFD").replace(/\p{M}/gu, "");

export function SectionList({ desk, settings, targets, query }: { desk: StarterDesk; settings: PictureSettings; targets: DropTargets; query: string }) {
  const t = useT();
  const actions = useDesignActions();
  const { busy, words } = useSyncExternalStore(desk.subscribe, desk.get);
  const wanted = plain(query).split(/\s+/).filter(Boolean);
  const found = desk.sections.filter(({ title, group }) => wanted.every((word) => plain(`${t(title)} ${t(group)}`).includes(word)));
  const put = (starter: Starter, place?: Place) => {
    void desk.add(starter, place === undefined ? {} : { place }).then((done) => {
      if (done) {
        actions.focus("canvas");
      }
    });
  };
  return (
    <>
      <p className={found.length === 0 ? "design-panel__note" : "visually-hidden"} role="status">
        {wanted.length > 0 ? t("admin-design-sections-found", { count: found.length }) : ""}
      </p>
      {SECTION_GROUPS.map((group) => {
        const some = found.filter((starter) => starter.group === group);
        return some.length === 0 ? null : (
          <section key={group} aria-label={t(group)}>
            <h2 className="design-panel__heading">{t(group)}</h2>
            <ul className="design-starters" aria-busy={busy !== null}>
              {some.map((starter) => (
                <li key={starter.name}>
                  <button
                    type="button"
                    className="design-starter"
                    // Not `disabled`: it would lose the focus while its pictures come.
                    aria-disabled={busy !== null}
                    onPointerDown={(event) => {
                      if (targets.current !== null) {
                        dragParts(event.nativeEvent, event.currentTarget, targets.current, {
                          moving: [],
                          label: t(starter.title),
                          drop: (place) => {
                            if (place !== null) {
                              put(starter, place);
                            }
                          },
                        });
                      }
                    }}
                    onClick={(event) => {
                      if (!wasDragged(event.currentTarget.ownerDocument)) {
                        put(starter);
                      }
                    }}
                  >
                    {words !== null && <StarterPicture starter={starter} words={words} settings={settings} />}
                    <span>{t(starter.title)}</span>
                  </button>
                </li>
              ))}
            </ul>
          </section>
        );
      })}
    </>
  );
}
