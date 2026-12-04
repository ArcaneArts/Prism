import { Suspense, lazy } from "react";
import { useEffects } from "./EffectsContext";

const LazyStaggeredText = lazy(() => import("../components/react-bits/staggered-text"));

export interface HeroTitleRevealProps {
  text: string;
  as?: "h1" | "h2" | "h3" | "span";
  className?: string;
}

/**
 * Word-staggered hero headline reveal powered by React Bits `StaggeredText`.
 * Renders plain static text immediately under `prefers-reduced-motion` or while effects are paused.
 */
export function HeroTitleReveal({ text, as = "h2", className }: HeroTitleRevealProps) {
  const { paused, reducedMotion } = useEffects();
  const Tag = as;

  if (paused || reducedMotion) {
    return <Tag className={className}>{text}</Tag>;
  }

  return (
    <Suspense fallback={<Tag className={className}>{text}</Tag>}>
      <LazyStaggeredText
        key={text}
        text={text}
        as={as}
        segmentBy="words"
        delay={45}
        duration={0.42}
        direction="bottom"
        blur={false}
        respectReducedMotion
        className={className}
      />
    </Suspense>
  );
}
