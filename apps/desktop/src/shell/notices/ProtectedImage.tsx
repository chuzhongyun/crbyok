import { useEffect, useState } from "react";
import { fetchControlResource, isControlApiUrl } from "../../api/client";

type ProtectedImageProps = {
  src: string;
  alt: string;
  className?: string;
};

export function ProtectedImage(props: ProtectedImageProps) {
  return isControlApiUrl(props.src)
    ? <ControlImage key={props.src} {...props} />
    : <img {...props} />;
}

function ControlImage({ src, ...imageProps }: ProtectedImageProps) {
  const [imageUrl, setImageUrl] = useState<string>();

  useEffect(() => {
    const controller = new AbortController();
    let objectUrl: string | undefined;

    void fetchControlResource(src, { signal: controller.signal })
      .then((response) => response.blob())
      .then((blob) => {
        const nextUrl = URL.createObjectURL(blob);
        if (controller.signal.aborted) {
          URL.revokeObjectURL(nextUrl);
          return;
        }
        objectUrl = nextUrl;
        setImageUrl(nextUrl);
      })
      .catch(() => {
        // Decorative images stay empty when loading fails.
      });

    return () => {
      controller.abort();
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [src]);

  return <img {...imageProps} src={imageUrl} />;
}
