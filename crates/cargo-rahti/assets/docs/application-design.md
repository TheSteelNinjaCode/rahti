# Application design recommendations

These suggestions apply when the user leaves the design open. Follow explicit
preferences and the application's established patterns. Rahti enforces none
of these choices.

## Pagination, Load more and infinite scroll

Choose how people move through results by what they need to do. Choose the
layout by the space available, including on tablets and in narrow windows.

| Task | Wider view | Narrower view |
| --- | --- | --- |
| Find a customer or revisit an invoice | Paginated table | Paginated compact rows or cards |
| Compare records across columns | Paginated table | Keep comparable columns together in a scrollable table |
| Browse a product catalog | Grid with pages or Load more | Cards with Load more or infinite scroll |
| Read a continuous activity feed | Infinite scroll or Load more | Same interaction in a single column |
| Choose from a few fixed options | Show all | Show all |

For example, a customer directory can show 25 rows on a wide screen and
the same 25 customers as cards on a phone. Keep the current page, filters
and sort order across layout changes. A resize alone needs no second fetch.
For shareable results, put the page and non-sensitive filters in the URL.
When someone opens a record and goes Back, restore their place.

Load more lets readers pause and reach the footer. For automatic loading,
consider a keyboard-accessible Load more fallback. Avoid overlapping requests
for the same batch, offer retry on failure and stop at the end. On long feeds,
check how many rows the browser retains (see `pulsepoint-performance.md`).

## Bounding the server query

For a growing collection, fetch only the first page for the initial render.
Use the same query logic for subsequent pages or RPC batches. Slicing a full
response in the browser still transfers every record.

- Try 20 to 25 table rows, 12 to 24 product cards or 10 to 20 media-heavy
  items per fetch. Adjust for payload size, latency and rendering cost.
  A page size selector might offer 10, 25, 50 and 100. Choose a server cap
  appropriate to the query and validate requested sizes against it.
- Apply access restrictions, search and filters before sorting and limiting
  each query. Include a unique tie-breaker in the order. Reset the page or
  cursor when the search, filters or order change.
- For numbered pages, an offset supports jumping directly to a page.
  For a changing feed, consider a cursor based on the last displayed row.

For example, a feed ordered by creation time and ID, both descending, can
fetch 21 records for a batch of 20. Return the first 20 and use the extra
record to decide whether more exist. When there is more, use the **20th**
record's time and ID as the cursor. The next query selects earlier times
or the same time with a smaller ID. The extra record starts the next batch
if the data is unchanged.

Check the empty case, an exact batch and one extra record. With 21 matching
records, the first response should contain 20 and the second just one.
