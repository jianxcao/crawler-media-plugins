import type { SVGProps } from "react";

type IconProps = SVGProps<SVGSVGElement>;

function svg(props: IconProps, children: React.ReactNode) {
  return (
    <svg
      width={16}
      height={16}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.75}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      {...props}
    >
      {children}
    </svg>
  );
}

export const FolderIcon = (p: IconProps) =>
  svg(p, <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z" />);

export const FilmIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <rect x={3} y={4} width={18} height={16} rx={2} />
      <path d="M7 4v16M17 4v16M3 10h4M3 14h4M17 10h4M17 14h4M7 12h10" />
    </>,
  );

export const FileIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8l-5-5Z" />
      <path d="M14 3v5h5" />
    </>,
  );

export const RefreshIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M21 12a9 9 0 1 1-2.64-6.36" />
      <path d="M21 3v6h-6" />
    </>,
  );

export const SearchIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <circle cx={11} cy={11} r={7} />
      <path d="m20 20-3.5-3.5" />
    </>,
  );

export const LinkIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M10 13a5 5 0 0 0 7.07 0l2.83-2.83a5 5 0 0 0-7.07-7.07L11 4.93" />
      <path d="M14 11a5 5 0 0 0-7.07 0L4.1 13.83a5 5 0 1 0 7.07 7.07L13 19.07" />
    </>,
  );

export const PlusIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M12 5v14M5 12h14" />
    </>,
  );

export const TrashIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M3 6h18M8 6V4h8v2M6 6l1 14a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-14" />
      <path d="M10 11v6M14 11v6" />
    </>,
  );

export const EditIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M12 20h9" />
      <path d="M16.5 3.5a2.12 2.12 0 1 1 3 3L7 19l-4 1 1-4 12.5-12.5Z" />
    </>,
  );

export const MoveIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z" />
      <path d="m12 11 3 2-3 2M9 13h6" />
    </>,
  );

export const CopyIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <rect x={9} y={9} width={11} height={11} rx={2} />
      <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
    </>,
  );

export const KeyIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <circle cx={7.5} cy={15.5} r={4.5} />
      <path d="m10.7 12.3 9.3-9.3M16 7l3 3M18 5l2 2" />
    </>,
  );

export const CloudIcon = (p: IconProps) =>
  svg(p, <path d="M6.5 19h11a4.5 4.5 0 0 0 .9-8.91A6 6 0 0 0 7 8a4 4 0 0 0-.5 11Z" />);

export const ShareIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <circle cx={18} cy={5} r={3} />
      <circle cx={6} cy={12} r={3} />
      <circle cx={18} cy={19} r={3} />
      <path d="m8.6 10.5 6.8-4M8.6 13.5l6.8 4" />
    </>,
  );

export const DownloadIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M12 3v12m0 0-4-4m4 4 4-4" />
      <path d="M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2" />
    </>,
  );

export const UploadIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M12 15V3m0 0-4 4m4-4 4 4" />
      <path d="M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2" />
    </>,
  );

export const CalendarIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <rect x={3} y={5} width={18} height={16} rx={2} />
      <path d="M16 3v4M8 3v4M3 10h18" />
    </>,
  );

export const ActivityIcon = (p: IconProps) =>
  svg(p, <path d="M3 12h4l3-8 4 16 3-8h4" />);

export const SlidersIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M1 14h6M9 8h6M17 16h6" />
    </>,
  );

export const SunIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <circle cx={12} cy={12} r={4} />
      <path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41" />
    </>,
  );

export const MoonIcon = (p: IconProps) =>
  svg(p, <path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8Z" />);

export const CloseIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M18 6 6 18M6 6l12 12" />
    </>,
  );

export const ChevronRightIcon = (p: IconProps) => svg(p, <path d="m9 18 6-6-6-6" />);

export const CheckIcon = (p: IconProps) => svg(p, <path d="m20 6-11 11-5-5" />);

export const MapPinIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M12 21s-7-5.33-7-11a7 7 0 1 1 14 0c0 5.67-7 11-7 11Z" />
      <circle cx={12} cy={10} r={2.5} />
    </>,
  );

export const PlayIcon = (p: IconProps) => svg(p, <path d="m7 4 13 8-13 8V4Z" />);

export const RouteIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <circle cx={6} cy={19} r={2.5} />
      <circle cx={18} cy={5} r={2.5} />
      <path d="M8.5 19H14a3 3 0 0 0 0-6h-4a3 3 0 0 1 0-6h5.5" />
    </>,
  );

export const ChevronDownIcon = (p: IconProps) => svg(p, <path d="m6 9 6 6 6-6" />);

export const EyeIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7Z" />
      <circle cx={12} cy={12} r={3} />
    </>,
  );

export const EyeOffIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M10.7 5.1A10.9 10.9 0 0 1 12 5c6.5 0 10 7 10 7a17.6 17.6 0 0 1-2.2 3.2" />
      <path d="M6.6 6.6A17.7 17.7 0 0 0 2 12s3.5 7 10 7a10.6 10.6 0 0 0 5.4-1.6" />
      <path d="M14.1 14.1a3 3 0 0 1-4.2-4.2" />
      <path d="m2 2 20 20" />
    </>,
  );

export const FolderPlusIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z" />
      <path d="M12 11v6M9 14h6" />
    </>,
  );

export const CheckSquareIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <rect x={3} y={3} width={18} height={18} rx={3} />
      <path d="m8 12 3 3 5-6" />
    </>,
  );

export const TerminalIcon = (p: IconProps) =>
  svg(
    p,
    <>
      <rect x={3} y={4} width={18} height={16} rx={2.5} />
      <path d="m7 9 3 3-3 3M13 15h4" />
    </>,
  );
