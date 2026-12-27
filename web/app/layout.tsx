import "./globals.css";
import Providers from "./providers";
export const metadata={title:"Dashboard"};
export default function L({children}:{children:React.ReactNode}){return <html lang="en"><body><Providers>{children}</Providers></body></html>}
