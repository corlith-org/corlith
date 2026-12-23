import { useEffect, useState } from "react";
import { likelyAddress } from "../../lib/mailAddress";
import { Button } from "../Button";
import { useWord } from "./context";

/** Until a pause in the typing: nobody is told of every letter. */
const A_PAUSE = 1000;

/** `value` as it was when the typing last paused. */
function usePaused(value: string): string {
  const [paused, setPaused] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => {
      setPaused(value);
    }, A_PAUSE);
    return () => {
      clearTimeout(timer);
    };
  }, [value]);
  return paused;
}

/** How much is written: in sight at once, read out after a pause. */
export function CharacterCount({ value, max }: { value: string; max: number | undefined }) {
  const word = useWord();
  const [first] = useState(value);
  const paused = usePaused(value);
  // As the host counts them.
  const say = (typed: string) => {
    const count = Array.from(typed).length;
    return max === undefined ? word("typed", { count }) : word("typed-of", { count, max });
  };
  return (
    <p className="ui-typed">
      <span aria-hidden="true">{say(value)}</span>
      <span className="visually-hidden" role="status">
        {paused === first ? "" : say(paused)}
      </span>
    </p>
  );
}

/** Offers the address that was probably meant. The one that was typed stays until it is taken. */
export function MailSuggestion({ value, id, onTaken }: { value: string; id: string; onTaken: () => void }) {
  const word = useWord();
  const paused = usePaused(value);
  const address = paused === value ? likelyAddress(value) : null;
  return (
    <div className="ui-suggestion">
      <p role="status">{address === null ? "" : word("mail-suggest", { address })}</p>
      {address !== null && (
        <Button
          onClick={() => {
            const input = document.getElementById(id);
            if (input instanceof HTMLInputElement) {
              input.value = address;
              onTaken();
              // The button goes; the keyboard stays where it was needed.
              input.focus();
            }
          }}
        >
          {word("mail-take", { address })}
        </Button>
      )}
    </div>
  );
}
