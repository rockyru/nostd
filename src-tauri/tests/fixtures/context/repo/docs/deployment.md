# Deployment

Synthetic evaluation fixture.

## Releasing to production

1. Tag the release and let CI build the container image.
2. Deploy to staging and run the smoke tests.
3. Promote the same image to production.

## Rollback

If error rates rise after a release, roll back by redeploying the previous
image tag. Database migrations are forward-only, so a rollback never reverts
the schema.
