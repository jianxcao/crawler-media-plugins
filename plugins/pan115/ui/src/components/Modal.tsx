import { useEffect, useRef, type ReactNode } from "react";
import { CloseIcon } from "../icons";

interface ModalProps {
  open: boolean;
  title: string;
  description?: string;
  onClose: () => void;
  footer?: ReactNode;
  wide?: boolean;
  children: ReactNode;
}

export function Modal({
  open,
  title,
  description,
  onClose,
  footer,
  wide = false,
  children,
}: ModalProps) {
  const closeRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (!open) return;
    closeRef.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  if (!open) return null;

  return (
    <div
      className="cm-p115-backdrop"
      role="presentation"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        className={`cm-p115-dialog${wide ? " cm-p115-dialog--wide" : ""}`}
        role="dialog"
        aria-modal="true"
        aria-label={title}
      >
        <div className="cm-p115-dialog__head">
          <div className="cm-p115-dialog__titles">
            <h3 className="cm-p115-dialog__title">{title}</h3>
            {description ? <p className="cm-p115-dialog__desc">{description}</p> : null}
          </div>
          <button
            ref={closeRef}
            type="button"
            className="cm-p115-icon-btn"
            aria-label="关闭弹窗"
            onClick={onClose}
          >
            <CloseIcon />
          </button>
        </div>
        <div className="cm-p115-dialog__body">{children}</div>
        {footer ? <div className="cm-p115-dialog__foot">{footer}</div> : null}
      </div>
    </div>
  );
}
