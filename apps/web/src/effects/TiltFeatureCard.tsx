import DepthCard, { type DepthCardProps } from "../components/react-bits/depth-card";
import { useEffects } from "./EffectsContext";

export type TiltFeatureCardProps = DepthCardProps;

/**
 * 3D perspective depth-tilt media card powered by React Bits `DepthCard` (0 extra deps).
 * Automatically disables 3D tilt on touch/mobile devices and when `prefers-reduced-motion` is on.
 */
export function TiltFeatureCard(props: TiltFeatureCardProps) {
  const { paused, reducedMotion } = useEffects();
  return (
    <DepthCard
      maxRotation={paused || reducedMotion ? 0 : (props.maxRotation ?? 8)}
      maxTranslation={paused || reducedMotion ? 0 : (props.maxTranslation ?? 10)}
      disableOnMobile={props.disableOnMobile ?? true}
      borderRadius={props.borderRadius ?? "0.75rem"}
      revealAnimation={paused || reducedMotion ? "none" : (props.revealAnimation ?? "fade")}
      {...props}
    />
  );
}
