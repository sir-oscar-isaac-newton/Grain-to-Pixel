import styles from '../../import.module.css';
import type { FrameBox } from '../frames';

interface Props {
  url: string;
  stripWidth: number;
  stripHeight: number;
  box: FrameBox;
  /** Film shown beside the frame on each side, in strip pixels; with it the frame is outlined. */
  margin?: number;
  /** The height it is drawn at when there is room. */
  height: number;
  /** The picture's name; without one it is decoration. */
  label?: string;
}

/** One frame cut from the strip where it is shown. */
export function FrameCrop({ url, stripWidth, stripHeight, box, margin = 0, height, label }: Props) {
  const width = box.width + 2 * margin;
  const share = (pixels: number) => `${(pixels / width) * 100}%`;
  return (
    <div
      className={styles.crop}
      role={label ? 'img' : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      data-keep-colours
      style={{
        width: `${(height * width) / stripHeight}px`,
        aspectRatio: `${width} / ${stripHeight}`,
      }}
    >
      <img
        src={url}
        alt=""
        draggable={false}
        style={{ width: share(stripWidth), left: share(margin - box.left) }}
      />
      {margin > 0 && (
        <span
          className={styles.cropFrame}
          style={{ left: share(margin), width: share(box.width) }}
        />
      )}
    </div>
  );
}
