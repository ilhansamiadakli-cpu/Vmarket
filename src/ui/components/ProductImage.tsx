import { useEffect, useState } from "react";

interface ProductImageProps {
  src: string | null | undefined;
  alt: string;
  monogramSource: string;
  loading?: "lazy" | "eager";
}

export function ProductImage({
  src,
  alt,
  monogramSource,
  loading = "lazy",
}: ProductImageProps) {
  const [failedSrc, setFailedSrc] = useState<string | null>(null);

  useEffect(() => {
    setFailedSrc(null);
  }, [src]);

  if (!src || failedSrc === src) {
    return (
      <span className="product-monogram" aria-hidden="true">
        {monogramSource.slice(0, 2).toUpperCase()}
      </span>
    );
  }

  return (
    <img
      src={src}
      alt={alt}
      loading={loading}
      referrerPolicy="no-referrer"
      onError={() => setFailedSrc(src)}
    />
  );
}
