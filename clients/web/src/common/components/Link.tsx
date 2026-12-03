// An in-app link: `<Link to="/usage">`. The route lives in the URL hash.

import type { AnchorHTMLAttributes, ReactNode } from "react";
import { hrefOf } from "../../app/router";

export interface LinkProps extends Omit<AnchorHTMLAttributes<HTMLAnchorElement>, "href"> {
  /** An in-app path, such as `/s/ses_0001`. */
  readonly to: string;
  readonly children?: ReactNode;
}

export function Link({ to, children, ...rest }: LinkProps) {
  return (
    <a href={hrefOf(to)} {...rest}>
      {children}
    </a>
  );
}
