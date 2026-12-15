import { Link, type InertiaLinkProps } from "@inertiajs/react";
import type { ButtonHTMLAttributes } from "react";
import { cx } from "../lib/cx";

export type ButtonVariant = "primary" | "secondary" | "danger" | "ghost";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
}

/** A button. Defaults to `type="button"` so it never submits a form by accident. */
export function Button({ variant = "secondary", type = "button", className, ...rest }: ButtonProps) {
  return <button type={type} className={cx("btn", `btn--${variant}`, className)} {...rest} />;
}

export type ButtonLinkProps = InertiaLinkProps & { variant?: ButtonVariant };

/** An Inertia link styled as a button. */
export function ButtonLink({ variant = "secondary", className, ...rest }: ButtonLinkProps) {
  return <Link className={cx("btn", `btn--${variant}`, className)} {...rest} />;
}
