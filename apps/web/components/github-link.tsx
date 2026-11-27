'use client';

import { useEffect, useState } from 'react';
import { GithubMark } from './icons';
import { GITHUB_REPO } from '@/lib/constants';

/* Live stargazer count for the nav GitHub button — fetched in the
 * browser because the page is statically prerendered: a build-time
 * fetch on shared CI egress hits GitHub's unauthenticated rate limit
 * and bakes null into the HTML, and Cloudflare has no incremental
 * cache to revalidate it. Client-side, each visitor's IP gets its
 * own 60/hr budget. Falls back to 'GitHub' on any failure. */
export const GithubLink = () => {
  const [stars, setStars] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    fetch(`https://api.github.com/repos${new URL(GITHUB_REPO).pathname}`)
      .then((res) => (res.ok ? res.json() : null))
      .then((data: { stargazers_count?: number } | null) => {
        const n = data?.stargazers_count;
        if (!cancelled && typeof n === 'number') {
          setStars(
            n >= 1000 ? `${(n / 1000).toFixed(1).replace(/\.0$/, '')}k` : `${n}`,
          );
        }
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);
  return (
    <a
      className='gh'
      href={GITHUB_REPO}
      target='_blank'
      rel='noopener noreferrer'
      data-od-id='nav-cta'
      aria-label={
        stars ? `Marvis on GitHub — ${stars} stars` : 'Marvis on GitHub'
      }>
      <GithubMark
        width={16}
        height={16}
      />
      <span className='gh-label'>{stars ? `★ ${stars}` : 'GitHub'}</span>
    </a>
  );
};
