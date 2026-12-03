import type { ComponentProps } from "react";
import controls from "./Controls.module.scss";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger" | "link";
export type ButtonSize = "medium" | "small";

const variantClass: Record<ButtonVariant, string> = {
  primary: controls.primary,
  secondary: controls.secondary,
  ghost: controls.ghost,
  danger: controls.dangerAction,
  link: controls.link,
};

export function Button({
  variant = "secondary",
  size = "medium",
  className,
  type = "button",
  ...props
}: ComponentProps<"button"> & {
  variant?: ButtonVariant;
  size?: ButtonSize;
}) {
  return (
    <button
      {...props}
      type={type}
      className={[
        variantClass[variant],
        size === "small" && variant !== "link" && controls.small,
        className,
      ].filter(Boolean).join(" ")}
    />
  );
}
