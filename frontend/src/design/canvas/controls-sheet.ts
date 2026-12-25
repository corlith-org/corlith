/**
 * The look of what the editor draws over the page, for the frame's constructed stylesheet: the
 * frame has no sheet of the editor's, and may have no style element. Fixed colours, with a light
 * edge round them, so that they are seen on any page. `--canvas-unit` undoes the canvas's scale.
 */
const BLUE = "#0b57d0";

export const CONTROLS_SHEET = `
html{overflow-x:hidden}
body{position:relative;min-height:100vh}
.canvas-shell{opacity:.45;pointer-events:none;user-select:none}
[data-part]{cursor:default}
[data-part] a,[data-part] button,[data-part] input,[data-part] summary{cursor:default}
[data-part] a{-webkit-user-drag:none}
[data-part] :is(video,audio,input[type=range],.part-box__link){pointer-events:none}
.canvas-page{min-height:12rem;-webkit-user-select:none;user-select:none}
.composer__text{-webkit-user-select:text;user-select:text}
.canvas-over{position:absolute;inset:0;z-index:2147483000;pointer-events:none;font:500 calc(12px*var(--canvas-unit,1))/1.2 system-ui,-apple-system,"Segoe UI",sans-serif;direction:ltr}
.canvas-over [hidden]{display:none!important}
.canvas-ring,.canvas-focus,.canvas-line,.canvas-area{position:absolute;box-sizing:border-box}
.canvas-ring{outline:calc(1.5px*var(--canvas-unit,1)) solid ${BLUE};box-shadow:0 0 0 calc(2.5px*var(--canvas-unit,1)) rgb(255 255 255/.7)}
.canvas-ring[data-moving]{outline-style:dashed;opacity:.6}
.canvas-focus{outline:none}
.canvas-focus:focus-visible{outline:calc(3px*var(--canvas-unit,1)) solid ${BLUE};outline-offset:calc(2px*var(--canvas-unit,1));box-shadow:0 0 0 calc(7px*var(--canvas-unit,1)) rgb(255 255 255/.75)}
.canvas-line{background:${BLUE};min-width:calc(4px*var(--canvas-unit,1));min-height:calc(4px*var(--canvas-unit,1));margin:calc(-2px*var(--canvas-unit,1)) 0 0 calc(-2px*var(--canvas-unit,1));border-radius:calc(2px*var(--canvas-unit,1));box-shadow:0 0 0 calc(1.5px*var(--canvas-unit,1)) #fff}
.canvas-area{border:calc(1px*var(--canvas-unit,1)) solid ${BLUE};background:rgb(11 87 208/.12)}
.canvas-tools{position:absolute;display:flex;white-space:nowrap;pointer-events:auto}
.canvas-tools button{display:inline-flex;align-items:center;justify-content:center;gap:calc(6px*var(--canvas-unit,1));min-width:calc(28px*var(--canvas-unit,1));height:calc(26px*var(--canvas-unit,1));padding:0 calc(8px*var(--canvas-unit,1));border:0;border-inline-start:calc(1px*var(--canvas-unit,1)) solid rgb(255 255 255/.35);background:${BLUE};color:#fff;font:inherit;cursor:pointer}
.canvas-tools button:first-child{border-inline-start:0;border-start-start-radius:calc(5px*var(--canvas-unit,1))}
.canvas-tools button:last-child{border-start-end-radius:calc(5px*var(--canvas-unit,1))}
.canvas-tools button:hover{background:#0842a0}
.canvas-tools .canvas-tools__move{cursor:grab;touch-action:none}
.canvas-width{position:absolute;width:calc(24px*var(--canvas-unit,1));height:calc(36px*var(--canvas-unit,1));margin:calc(-18px*var(--canvas-unit,1)) 0 0 calc(-12px*var(--canvas-unit,1));cursor:ew-resize;touch-action:none;pointer-events:auto;outline:none}
.canvas-width::before{content:"";position:absolute;inset-block:0;left:50%;width:calc(6px*var(--canvas-unit,1));margin-left:calc(-3px*var(--canvas-unit,1));border-radius:calc(3px*var(--canvas-unit,1));background:${BLUE};box-shadow:0 0 0 calc(1.5px*var(--canvas-unit,1)) #fff}
.canvas-width:focus-visible{outline:calc(3px*var(--canvas-unit,1)) solid ${BLUE};border-radius:calc(4px*var(--canvas-unit,1));background:rgb(255 255 255/.8)}
.canvas-empty{display:grid;place-items:center;min-height:5rem;border:1px dashed rgb(95 107 122/.7);border-radius:6px}
.canvas-empty button{min-height:28px;padding:4px 12px;border:1px solid rgb(95 107 122/.5);border-radius:6px;background:#fff;color:#1b1f24;font:500 13px/1.3 system-ui,-apple-system,"Segoe UI",sans-serif;cursor:pointer}
.canvas-empty button:hover{border-color:${BLUE};color:${BLUE}}
.canvas-empty:has([data-main]){min-height:14rem;align-content:center;gap:12px}
.canvas-empty button[data-main]{min-height:40px;padding:8px 20px;border-color:${BLUE};background:${BLUE};color:#fff;font-weight:600;font-size:15px}
.canvas-empty button[data-main]:hover{color:#fff;filter:brightness(.92)}
.canvas-card{border:1px solid rgb(95 107 122/.35);border-radius:6px;padding:1rem;background:rgb(95 107 122/.08)}
.canvas-card__name{margin:0;font-weight:600}
.composer__inline{display:block;position:relative}
.composer__inline .composer__text{display:block;min-height:1em;padding:0;border:0;outline:none;cursor:text;background:transparent}
.composer__inline .composer__text:focus-visible{outline:none!important;box-shadow:none!important}
.composer__inline .composer__text:empty::before{content:"\\200b"}
.composer__inline .composer__marks,.composer__inline .composer__link-form{position:absolute;z-index:2147483001;bottom:calc(100% + 8px);inset-inline-start:0;display:flex;flex-wrap:nowrap;gap:2px;padding:4px;border:1px solid #c9ced6;border-radius:8px;background:#fff;color:#1b1f24;box-shadow:0 4px 16px rgb(0 0 0/.18);font:500 13px/1.3 system-ui,-apple-system,"Segoe UI",sans-serif;letter-spacing:0;text-transform:none;white-space:nowrap}
.canvas-page :is(li,td,th) .composer__inline:not(:focus-within)>.composer__marks{display:none}
.canvas-page .composition__table-wrap:has(.composer__inline){overflow:visible}
.composer__inline .composer__link-form{bottom:auto;top:calc(100% + 8px);gap:6px;align-items:center}
.composer__inline .composer__marks .btn,.composer__inline .composer__link-form .btn{min-height:28px;min-width:28px;padding:2px 8px;font:inherit;color:#1b1f24;background:transparent;border-color:transparent}
.composer__inline .btn:hover{background:#eef1f5}
.composer__inline .btn:disabled{opacity:.45}
.composer__inline .composer__link-form .input{font:inherit;min-width:16rem;padding:4px 8px;color:#1b1f24;background:#fff;border:1px solid #8a94a3;border-radius:5px}
.composer__inline .field__error{color:#a1221a}
`;
