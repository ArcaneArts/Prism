import { cn } from "@prism/ui";
import { LuminousType, type LuminousTypeTag } from "../components/react-bits/luminous-type";
import { useEffects } from "./EffectsContext";

export interface LuminousHeadingProps {
  text: string;
  as?: LuminousTypeTag;
  accentHex?: string;
  fontSize?: number | string;
  fontWeight?: number;
  className?: string;
}

/**
 * Subtle accent-tinted spotlight heading powered by React Bits `LuminousType` (0 extra deps).
 * Falls back to crisp static text when effects are paused or reduced motion is requested.
 */
export function LuminousHeading({
  text,
  as = "h2",
  accentHex,
  fontSize = "1.75rem",
  fontWeight = 700,
  className,
}: LuminousHeadingProps) {
  const { paused, reducedMotion, accentHex: ctxAccent } = useEffects();
  const tint = accentHex ?? ctxAccent;

  if (paused || reducedMotion) {
    const Tag = as;
    return <Tag className={cn("font-bold tracking-tight text-foreground", className)}>{text}</Tag>;
  }

  return (
    <LuminousType
      text={text}
      as={as}
      fontSize={fontSize}
      fontWeight={fontWeight}
      color="#f4f4f5"
      tint={tint}
      baseOpacity={0.72}
      radius={140}
      softness={0.85}
      idle="drift"
      driftSpeed={0.35}
      className={className}
    />
  );
}
