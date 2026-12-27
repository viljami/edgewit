// The README's badge: the same number as the home page, so it never has to be written by hand.
import { overall } from '../components/parity';

const LABEL = 116;
const VALUE = 40;

export function GET() {
	const width = LABEL + VALUE;
	const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="20" role="img" aria-label="OpenSearch API: ${overall}%">
<title>OpenSearch API: ${overall}%</title>
<clipPath id="r"><rect width="${width}" height="20" rx="3"/></clipPath>
<g clip-path="url(#r)"><rect width="${LABEL}" height="20" fill="#444"/><rect x="${LABEL}" width="${VALUE}" height="20" fill="#0c7468"/></g>
<g fill="#fff" text-anchor="middle" font-family="Verdana,DejaVu Sans,sans-serif" font-size="11"><text x="${LABEL / 2}" y="14">OpenSearch API</text><text x="${LABEL + VALUE / 2}" y="14">${overall}%</text></g>
</svg>
`;
	return new Response(svg, { headers: { 'Content-Type': 'image/svg+xml' } });
}
