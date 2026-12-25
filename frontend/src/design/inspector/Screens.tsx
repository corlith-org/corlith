/** Screen sizes to choose among, by a tick for each. */
import { useT } from "../../hooks/useMessages";
import type { Device } from "../../types/design";
import { deviceName } from "../controls/words";
import { useSite } from "../site/store";

export function Screens({ legend, value, onChange, help, field }: { legend: string; value: readonly string[]; onChange: (names: string[]) => void; help?: { id: string; text: string }; field?: string }) {
  const t = useT();
  const devices = useSite((state) => state.saved.devices);
  return (
    <fieldset className="design-checks" data-field={field} aria-describedby={help?.id}>
      <legend>{legend}</legend>
      {[undefined, ...devices.map((device: Device) => device.name)].map((device) => {
        const name = device ?? "wide";
        return (
          <label key={name} className="design-check">
            <input type="checkbox" checked={value.includes(name)} onChange={(event) => { onChange(event.target.checked ? [...value, name] : value.filter((one) => one !== name)); }} />
            <span>{deviceName(t, device)}</span>
          </label>
        );
      })}
      {help !== undefined && <p id={help.id} className="design-note">{help.text}</p>}
    </fieldset>
  );
}
