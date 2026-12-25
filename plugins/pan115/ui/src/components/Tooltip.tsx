import { cloneElement, isValidElement, useEffect, useRef, useState, type ReactElement, type ReactNode, type Ref } from "react";
import {
  FloatingArrow,
  FloatingPortal,
  arrow,
  autoUpdate,
  flip,
  offset,
  safePolygon,
  shift,
  useDismiss,
  useFloating,
  useFocus,
  useHover,
  useInteractions,
  useMergeRefs,
  useRole,
  useTransitionStyles,
  type Placement,
} from "@floating-ui/react";

interface TooltipProps {
  content: ReactNode;
  children: ReactElement<Record<string, unknown>>;
  placement?: Placement;
  maxWidth?: number;
  disabled?: boolean;
  dismissOnReferencePress?: boolean;
}

/**
 * Host-aligned Floating UI tooltip for icon buttons and truncated metadata.
 * Renders via FloatingPortal so tooltips escape scroll/virtual containers.
 */
export function Tooltip({
  content,
  children,
  placement = "top",
  maxWidth = 320,
  disabled = false,
  dismissOnReferencePress = true,
}: TooltipProps) {
  const [open, setOpen] = useState(false);
  const arrowRef = useRef<SVGSVGElement | null>(null);
  const effectiveOpen = open && !disabled && content !== null && content !== undefined && content !== "";

  useEffect(() => {
    if (disabled) setOpen(false);
  }, [disabled]);

  const { refs, floatingStyles, context } = useFloating({
    open: effectiveOpen,
    onOpenChange: (nextOpen) => setOpen(disabled ? false : nextOpen),
    placement,
    whileElementsMounted: autoUpdate,
    middleware: [offset(8), flip({ padding: 8 }), shift({ padding: 8 }), arrow({ element: arrowRef })],
  });

  const { getReferenceProps, getFloatingProps } = useInteractions([
    useHover(context, {
      enabled: !disabled,
      move: false,
      delay: { open: 180, close: 0 },
      handleClose: safePolygon(),
    }),
    useFocus(context, { enabled: !disabled }),
    useDismiss(context, {
      enabled: !disabled,
      referencePress: dismissOnReferencePress,
      referencePressEvent: "pointerdown",
    }),
    useRole(context, { enabled: !disabled, role: "tooltip" }),
  ]);

  const { isMounted, styles: transitionStyles } = useTransitionStyles(context, {
    duration: { open: 130, close: 80 },
    initial: { opacity: 0, transform: "translateY(2px) scale(0.98)" },
  });

  const childRef = isValidElement(children)
    ? (children.props as { ref?: Ref<Element> }).ref
    : undefined;
  const referenceRef = useMergeRefs<Element>([refs.setReference, childRef]);

  if (!isValidElement(children)) return children;

  return (
    <>
      {cloneElement(children, getReferenceProps({ ...children.props, ref: referenceRef }))}
      {isMounted ? (
        <FloatingPortal>
          <div
            ref={refs.setFloating}
            style={{ ...floatingStyles, maxWidth, zIndex: 120, pointerEvents: "none" }}
            {...getFloatingProps()}
          >
            <div className="cm-p115-tooltip" style={transitionStyles}>
              <FloatingArrow
                ref={arrowRef}
                context={context}
                width={10}
                height={5}
                tipRadius={2}
                fill="var(--tooltip-bg, rgba(16, 18, 26, 0.97))"
                strokeWidth={1}
                stroke="var(--tooltip-stroke, rgba(243, 245, 249, 0.12))"
              />
              {content}
            </div>
          </div>
        </FloatingPortal>
      ) : null}
    </>
  );
}
